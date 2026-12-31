use std::collections::VecDeque;

use super::*;

const A: NodeId = NodeId([1; 32]);
const B: NodeId = NodeId([2; 32]);
const C: NodeId = NodeId([3; 32]);

/// Lien en mémoire.
#[derive(Debug, Default)]
struct Mem {
    incoming: VecDeque<(NodeId, u8)>,
    /// Trame rendue sans fin, une fois `incoming` vide.
    endless: Option<(NodeId, u8)>,
    failure: Option<TransportError>,
    sent: Vec<u8>,
    released: usize,
}

impl Transport for Mem {
    fn send(&mut self, _to: &Destination, frame: Frame) -> Result<(), TransportError> {
        if let Some(failure) = self.failure.clone() {
            return Err(failure);
        }
        self.sent.extend(frame.bytes);
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        let (from, byte) = self.incoming.pop_front().or(self.endless)?;
        Some((from, Frame { bytes: vec![byte] }))
    }

    fn poll_released(&mut self, _now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        let bytes = std::mem::take(&mut self.released);
        let neighbor = NodeId([9; 32]);
        (bytes > 0).then_some((neighbor, ReleasedBytes(bytes)))
    }
}

impl PacedTransport for Mem {
    fn released(&mut self, _now: Millis) -> ReleasedBytes {
        ReleasedBytes(std::mem::take(&mut self.released))
    }
}

fn frame(byte: u8) -> Frame {
    Frame { bytes: vec![byte] }
}

fn holding(from: NodeId, bytes: &[u8]) -> Mem {
    Mem {
        incoming: bytes.iter().map(|&byte| (from, byte)).collect(),
        ..Mem::default()
    }
}

fn group(a: Mem, b: Mem, c: Mem) -> Group<Mem> {
    Group::new(vec![(A, a), (B, b), (C, c)])
}

fn received(group: &mut Group<Mem>) -> Option<(NodeId, u8)> {
    let (from, frame) = group.poll_recv()?;
    Some((from, *frame.bytes.first().expect("octet")))
}

fn sent(group: &Group<Mem>) -> Vec<Vec<u8>> {
    group.links.iter().map(|(_, l)| l.sent.clone()).collect()
}

#[test]
fn a_link_that_is_always_full_does_not_hold_back_the_others() {
    let endless = || Mem {
        endless: Some((A, 1)),
        ..Mem::default()
    };
    for rank in 0..3 {
        let mut group = group(Mem::default(), Mem::default(), Mem::default());
        // Une trame lue sur le lien d'avant amène le tour à `rank`.
        group.links[(rank + 2) % 3].1.incoming = [(B, 0)].into();
        assert_eq!(received(&mut group), Some((B, 0)));
        assert_eq!(group.next, rank, "départ");
        group.links[0].1 = endless();
        group.links[2].1 = holding(C, &[9]);
        let got: Vec<_> = (0..3).map(|_| received(&mut group)).collect();
        assert!(
            got.contains(&Some((C, 9))),
            "départ au rang {rank} : {got:?}"
        );
    }
}

#[test]
fn each_link_is_tried_once_at_most_and_none_means_all_are_empty() {
    let mut group = group(Mem::default(), Mem::default(), holding(C, &[9]));
    assert_eq!(received(&mut group), Some((C, 9)));
    assert_eq!(received(&mut group), None);
    group.links[1].1.incoming = [(B, 7)].into();
    assert_eq!(received(&mut group), Some((B, 7)));
}

#[test]
fn a_group_without_a_link_receives_nothing() {
    let mut group = Group::<Mem>::new(Vec::new());
    assert_eq!(received(&mut group), None);
}

#[test]
fn a_mute_or_failing_link_changes_nothing_for_the_others() {
    for failure in [TransportError::Unreachable, TransportError::Closed] {
        let broken = Mem {
            failure: Some(failure.clone()),
            ..Mem::default()
        };
        let mut group = group(broken, Mem::default(), holding(C, &[5, 6]));
        assert_eq!(group.send(&Destination::Peer(A), frame(1)), Err(failure));
        assert_eq!(group.send(&Destination::Peer(B), frame(2)), Ok(()));
        assert_eq!(group.send(&Destination::Peer(C), frame(3)), Ok(()));
        assert_eq!(sent(&group), [vec![], vec![2], vec![3]]);
        assert_eq!(received(&mut group), Some((C, 5)));
        assert_eq!(received(&mut group), Some((C, 6)));
    }
}

#[test]
fn a_frame_for_a_neighbor_leaves_by_its_link_only() {
    let mut group = group(Mem::default(), Mem::default(), Mem::default());
    assert_eq!(group.send(&Destination::Peer(B), frame(4)), Ok(()));
    assert_eq!(sent(&group), [vec![], vec![4], vec![]]);
    for to in [Destination::Peer(NodeId([9; 32])), Destination::Broadcast] {
        let refused = group.send(&to, frame(5));
        assert_eq!(refused, Err(TransportError::Unreachable), "{to:?}");
    }
    assert_eq!(sent(&group), [vec![], vec![4], vec![]]);
}

#[test]
fn the_frames_of_one_link_keep_their_order() {
    let mut group = group(holding(A, &[1, 2, 3]), holding(B, &[4, 5]), Mem::default());
    let got: Vec<_> = std::iter::from_fn(|| received(&mut group))
        .take(6)
        .collect();
    assert_eq!(got, [(A, 1), (B, 4), (A, 2), (B, 5), (A, 3)]);
}

#[test]
fn the_released_bytes_add_up_the_links_and_the_frames_that_no_link_took() {
    let holding = |released| Mem {
        released,
        ..Mem::default()
    };
    let mut group = group(holding(2), holding(3), holding(4));
    for byte in [1, 2] {
        let _ = group.send(
            &Destination::Broadcast,
            Frame {
                bytes: vec![byte; 10],
            },
        );
    }
    assert_eq!(group.released(Millis(0)), ReleasedBytes(29));
    assert_eq!(group.released(Millis(0)), ReleasedBytes(0));
    group.links[0].1.released = usize::MAX;
    group.links[1].1.released = 1;
    assert_eq!(group.released(Millis(0)), ReleasedBytes(usize::MAX));
}

#[test]
fn each_link_announces_its_own_neighbor_until_none_is_left() {
    let of = |released| Mem {
        released,
        ..Mem::default()
    };
    let mut group = group(of(0), of(7), of(5));
    let named = |bytes| Some((NodeId([9; 32]), ReleasedBytes(bytes)));
    assert_eq!(group.poll_released(Millis(0)), named(7));
    assert_eq!(group.poll_released(Millis(0)), named(5));
    assert_eq!(group.poll_released(Millis(0)), None);
}

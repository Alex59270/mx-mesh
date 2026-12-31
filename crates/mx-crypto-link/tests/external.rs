//! Le mode `external` : rien n'est chiffré, la raison est exigée.

mod common;

use common::{Pipe, A, B};
use mx_core::Millis;
use mx_crypto_link::{BlankReason, ExternalLink, LinkBudget, Overhead, Reason, ReleasedBytes};
use mx_ports::{Destination, Frame, Transport};

fn reason() -> Reason {
    Reason::parse("tunnel WireGuard").expect("raison")
}

#[test]
fn a_blank_reason_is_refused() {
    for blank in ["", " ", "   ", "\t\n", "\u{a0}"] {
        assert_eq!(Reason::parse(blank), Err(BlankReason), "{blank:?}");
    }
}

#[test]
fn the_reason_is_readable_as_given() {
    let pipe = Pipe::default();
    let link = ExternalLink::new(pipe, reason(), LinkBudget(1_232)).expect("lien");
    assert_eq!(link.reason().as_str(), "tunnel WireGuard");
}

#[test]
fn the_inner_link_stays_readable() {
    let pipe = Pipe::default();
    pipe.0.borrow_mut().drained = 3;
    let link = ExternalLink::new(pipe, reason(), LinkBudget(1_232)).expect("lien");
    assert_eq!(link.inner().0.borrow().drained, 3);
}

#[test]
fn frames_pass_unchanged_both_ways() {
    let pipe = Pipe::default();
    let mut link = ExternalLink::new(pipe.clone(), reason(), LinkBudget(1_232)).expect("lien");
    let frame = Frame {
        bytes: b"en clair".to_vec(),
    };
    link.send(&Destination::Broadcast, frame.clone())
        .expect("émise");
    assert_eq!(pipe.take_sent(), [b"en clair".to_vec()]);
    pipe.deliver(B, b"reponse");
    let (peer, back) = link.poll_recv().expect("reçue");
    assert_eq!((peer, back.bytes), (B, b"reponse".to_vec()));
    assert_eq!(link.poll_recv(), None);
    pipe.0.borrow_mut().failing = true;
    assert!(link.send(&Destination::Peer(A), frame).is_err());
}

#[test]
fn nothing_is_taken_off_the_budget_nor_the_released_bytes() {
    for budget in [200, 201] {
        let pipe = Pipe::default();
        let mut link = ExternalLink::new(pipe.clone(), reason(), LinkBudget(budget)).expect("lien");
        assert_eq!(link.budget(), LinkBudget(budget));
        pipe.0.borrow_mut().drained = 42;
        assert_eq!(link.release(Millis(0)), ReleasedBytes(42));
    }
    let refused = ExternalLink::new(Pipe::default(), reason(), LinkBudget(199));
    let error = refused.map(|_| ()).expect_err("199 o");
    assert_eq!(
        (error.inner, error.overhead),
        (LinkBudget(199), Overhead(0))
    );
}

#[test]
fn what_the_inner_link_announces_passes_unchanged() {
    let pipe = Pipe::default();
    let mut link = ExternalLink::new(pipe.clone(), reason(), LinkBudget(1_232)).expect("lien");
    assert_eq!(link.poll_released(Millis(0)), None);
    pipe.0.borrow_mut().drained = 9;
    assert_eq!(link.poll_released(Millis(0)), Some((B, ReleasedBytes(9))));
}

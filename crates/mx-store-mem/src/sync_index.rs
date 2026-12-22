//! Arbre AVL augmenté par empreinte additive : insertions, suppressions, parcours paginé et
//! empreintes de plage en O(log N).

use std::cmp::Ordering;

use mx_ports::{SyncDigest, SyncKey, SyncRange};

#[derive(Debug)]
struct Node {
    key: SyncKey,
    digest: SyncDigest,
    height: u8,
    left: Option<Box<Node>>,
    right: Option<Box<Node>>,
}

impl Node {
    fn new(key: SyncKey) -> Box<Self> {
        Box::new(Self {
            key,
            digest: SyncDigest::singleton(&key.id),
            height: 1,
            left: None,
            right: None,
        })
    }

    fn update(&mut self) {
        let left_height = height(&self.left);
        let right_height = height(&self.right);
        self.height = 1_u8.saturating_add(left_height.max(right_height));
        let mut digest = self
            .left
            .as_deref()
            .map_or(SyncDigest::EMPTY, |left| left.digest);
        digest.add_id(&self.key.id);
        if let Some(right) = self.right.as_deref() {
            digest = digest.combine(right.digest);
        }
        self.digest = digest;
    }

    fn balance_factor(&self) -> i16 {
        i16::from(height(&self.left)).saturating_sub(i16::from(height(&self.right)))
    }
}

fn height(node: &Option<Box<Node>>) -> u8 {
    node.as_deref().map_or(0, |n| n.height)
}

fn rotate_right(mut root: Box<Node>) -> Box<Node> {
    let Some(mut pivot) = root.left.take() else {
        return root;
    };
    root.left = pivot.right.take();
    root.update();
    pivot.right = Some(root);
    pivot.update();
    pivot
}

fn rotate_left(mut root: Box<Node>) -> Box<Node> {
    let Some(mut pivot) = root.right.take() else {
        return root;
    };
    root.right = pivot.left.take();
    root.update();
    pivot.left = Some(root);
    pivot.update();
    pivot
}

fn rebalance(mut node: Box<Node>) -> Box<Node> {
    node.update();
    let balance = node.balance_factor();
    if balance > 1 {
        if node.left.as_deref().is_some_and(|l| l.balance_factor() < 0) {
            if let Some(left) = node.left.take() {
                node.left = Some(rotate_left(left));
            }
        }
        return rotate_right(node);
    }
    if balance < -1 {
        if node
            .right
            .as_deref()
            .is_some_and(|r| r.balance_factor() > 0)
        {
            if let Some(right) = node.right.take() {
                node.right = Some(rotate_right(right));
            }
        }
        return rotate_left(node);
    }
    node
}

fn insert_node(node: Option<Box<Node>>, key: SyncKey) -> Box<Node> {
    let Some(mut node) = node else {
        return Node::new(key);
    };
    match key.cmp(&node.key) {
        Ordering::Less => {
            node.left = Some(insert_node(node.left.take(), key));
            rebalance(node)
        }
        Ordering::Greater => {
            node.right = Some(insert_node(node.right.take(), key));
            rebalance(node)
        }
        Ordering::Equal => node,
    }
}

fn take_min(mut node: Box<Node>) -> (SyncKey, Option<Box<Node>>) {
    match node.left.take() {
        Some(left) => {
            let (min_key, new_left) = take_min(left);
            node.left = new_left;
            (min_key, Some(rebalance(node)))
        }
        None => (node.key, node.right.take()),
    }
}

fn remove_node(node: Option<Box<Node>>, target: &SyncKey) -> Option<Box<Node>> {
    let mut node = node?;
    match target.cmp(&node.key) {
        Ordering::Less => {
            node.left = remove_node(node.left.take(), target);
            Some(rebalance(node))
        }
        Ordering::Greater => {
            node.right = remove_node(node.right.take(), target);
            Some(rebalance(node))
        }
        Ordering::Equal => match (node.left.take(), node.right.take()) {
            (None, right) => right,
            (left, None) => left,
            (left, Some(right)) => {
                let (successor, new_right) = take_min(right);
                node.key = successor;
                node.left = left;
                node.right = new_right;
                Some(rebalance(node))
            }
        },
    }
}

fn collect_after(
    node: Option<&Node>,
    after: Option<&SyncKey>,
    limit: usize,
    out: &mut Vec<SyncKey>,
) {
    let Some(node) = node else {
        return;
    };
    if out.len() >= limit {
        return;
    }
    let keep = after.is_none_or(|cursor| node.key > *cursor);
    if keep {
        collect_after(node.left.as_deref(), after, limit, out);
        if out.len() >= limit {
            return;
        }
        out.push(node.key);
    }
    collect_after(node.right.as_deref(), after, limit, out);
}

#[derive(Debug, Default)]
pub(crate) struct PriorityIndex {
    root: Option<Box<Node>>,
    #[cfg(test)]
    last_digest_visits: std::cell::Cell<usize>,
}

impl PriorityIndex {
    pub(crate) fn insert(&mut self, key: SyncKey) {
        self.root = Some(insert_node(self.root.take(), key));
    }

    pub(crate) fn remove(&mut self, key: &SyncKey) {
        self.root = remove_node(self.root.take(), key);
    }

    pub(crate) fn keys_after(&self, after: Option<&SyncKey>, limit: usize) -> Vec<SyncKey> {
        if limit == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        collect_after(self.root.as_deref(), after, limit, &mut out);
        out
    }

    pub(crate) fn digest(&self, range: SyncRange) -> SyncDigest {
        #[cfg(test)]
        self.last_digest_visits.set(0);
        if range.is_empty() {
            return SyncDigest::EMPTY;
        }
        let upper = match range.upper {
            Some(bound) => self.prefix_lt(bound),
            None => self
                .root
                .as_deref()
                .map_or(SyncDigest::EMPTY, |root| root.digest),
        };
        let lower = match range.lower {
            Some(bound) => self.prefix_lt(bound),
            None => SyncDigest::EMPTY,
        };
        upper.difference(lower).unwrap_or(SyncDigest::EMPTY)
    }

    fn prefix_lt(&self, bound: SyncKey) -> SyncDigest {
        let mut acc = SyncDigest::EMPTY;
        let mut cursor = self.root.as_deref();
        while let Some(node) = cursor {
            #[cfg(test)]
            self.last_digest_visits
                .set(self.last_digest_visits.get().saturating_add(1));
            if node.key < bound {
                if let Some(left) = node.left.as_deref() {
                    acc = acc.combine(left.digest);
                }
                acc.add_id(&node.key.id);
                cursor = node.right.as_deref();
            } else {
                cursor = node.left.as_deref();
            }
        }
        acc
    }

    #[cfg(test)]
    pub(crate) fn last_digest_visits(&self) -> usize {
        self.last_digest_visits.get()
    }

    #[cfg(test)]
    pub(crate) fn height(&self) -> u8 {
        height(&self.root)
    }

    #[cfg(test)]
    pub(crate) fn root_key(&self) -> Option<SyncKey> {
        self.root.as_deref().map(|n| n.key)
    }

    #[cfg(test)]
    pub(crate) fn assert_invariants(&self) {
        fn check(
            node: &Option<Box<Node>>,
            min: Option<SyncKey>,
            max: Option<SyncKey>,
        ) -> (u8, SyncDigest) {
            let Some(n) = node.as_deref() else {
                return (0, SyncDigest::EMPTY);
            };
            if let Some(lo) = min {
                assert!(n.key > lo, "ordre BST violé (borne basse)");
            }
            if let Some(hi) = max {
                assert!(n.key < hi, "ordre BST violé (borne haute)");
            }
            let (lh, ld) = check(&n.left, min, Some(n.key));
            let (rh, rd) = check(&n.right, Some(n.key), max);
            assert_eq!(n.height, 1 + lh.max(rh), "hauteur incohérente");
            let bf = i16::from(lh) - i16::from(rh);
            assert!(
                (-1..=1).contains(&bf),
                "facteur d'équilibre AVL violé : {bf}"
            );
            let expected_digest = ld.combine(SyncDigest::singleton(&n.key.id)).combine(rd);
            assert_eq!(
                n.digest, expected_digest,
                "empreinte de sous-arbre incohérente"
            );
            (n.height, expected_digest)
        }
        let _ = check(&self.root, None, None);
    }
}

//! Seau de jetons en temps monotone, partagé à parts égales entre ses membres.

use alloc::vec::Vec;

use mx_core::Millis;

use crate::engine::LinkId;

/// Un jeton, en millièmes : un débit en jetons par seconde s'écrit alors en millièmes par
/// milliseconde, sans reste.
const TOKEN: u64 = 1_000;

/// Membre du seau : un lien ouvert, ou `None` pour l'ensemble des liens qui ne le sont pas.
pub(crate) type Member = Option<LinkId>;

/// La part d'un membre contient `rafale / membres` jetons, un au moins : avec plus de membres que
/// la rafale ne compte de jetons, le seau peut en contenir un par membre. Le remplissage est réparti à
/// parts égales, et ce qu'une part pleine ne prend pas va aux autres. Un membre qui entre ou sort
/// ne crée aucun jeton.
#[derive(Debug)]
pub(crate) struct ShareBucket {
    burst: u64,
    per_second: u64,
    /// Ce qu'aucune part ne contient.
    spare: u64,
    /// Ce que [`Self::spend_owing`] a pris au-delà d'une part, à rembourser avant tout remplissage.
    owed: u64,
    members: Vec<(Member, u64)>,
    refilled_at: Option<Millis>,
}

impl ShareBucket {
    /// Seau plein.
    #[must_use]
    pub(crate) fn new(burst: u32, per_second: u32) -> Self {
        let burst = u64::from(burst).saturating_mul(TOKEN);
        Self {
            burst,
            per_second: u64::from(per_second),
            spare: burst,
            owed: 0,
            members: Vec::new(),
            refilled_at: None,
        }
    }

    fn count(&self) -> u64 {
        u64::try_from(self.members.len()).unwrap_or(u64::MAX)
    }

    fn share_cap(&self) -> u64 {
        self.burst
            .checked_div(self.count())
            .unwrap_or(self.burst)
            .max(TOKEN)
    }

    fn total_cap(&self) -> u64 {
        self.burst.max(self.count().saturating_mul(TOKEN))
    }

    fn level(&self, member: Member) -> Option<u64> {
        self.members
            .iter()
            .find_map(|&(held, level)| (held == member).then_some(level))
    }

    /// Fait entrer `member`, s'il n'y est pas : les parts se resserrent et il prend la sienne sur
    /// ce qu'elles rendent et sur le reste.
    pub(crate) fn join(&mut self, member: Member) {
        if self.level(member).is_some() {
            return;
        }
        self.members.push((member, 0));
        let cap = self.share_cap();
        for (_, level) in &mut self.members {
            let excess = level.saturating_sub(cap);
            *level = level.saturating_sub(excess);
            self.spare = self.spare.saturating_add(excess);
        }
        let taken = cap.min(self.spare);
        if let Some((_, level)) = self.members.last_mut() {
            *level = taken;
            self.spare = self.spare.saturating_sub(taken);
        }
        self.share_out(0);
    }

    pub(crate) fn leave(&mut self, member: Member) {
        let Some(at) = self.members.iter().position(|&(held, _)| held == member) else {
            return;
        };
        let (_, level) = self.members.remove(at);
        self.spare = self.spare.saturating_add(level);
        self.share_out(0);
    }

    /// Remplit de ce que le temps écoulé depuis le dernier appel a produit. Le premier appel et un
    /// instant antérieur au précédent ne produisent rien.
    pub(crate) fn refill(&mut self, now: Millis) {
        let since = self.refilled_at.map_or(0, |at| now.0.saturating_sub(at.0));
        self.refilled_at = Some(self.refilled_at.map_or(now, |at| at.max(now)));
        let gain = since.saturating_mul(self.per_second);
        let paid = gain.min(self.owed);
        self.owed = self.owed.saturating_sub(paid);
        self.share_out(gain.saturating_sub(paid));
    }

    fn share_out(&mut self, gain: u64) {
        let cap = self.share_cap();
        let mut pool = self.spare.saturating_add(gain);
        // Chaque tour remplit au moins une part ou ne laisse qu'un reste indivisible.
        for _ in 0..self.members.len() {
            let open = self
                .members
                .iter()
                .filter(|(_, level)| *level < cap)
                .count();
            let share = u64::try_from(open)
                .ok()
                .and_then(|open| pool.checked_div(open))
                .unwrap_or(0);
            if share == 0 {
                break;
            }
            for (_, level) in &mut self.members {
                let given = share.min(cap.saturating_sub(*level));
                *level = level.saturating_add(given);
                pool = pool.saturating_sub(given);
            }
        }
        let held = self
            .members
            .iter()
            .fold(0_u64, |sum, (_, level)| sum.saturating_add(*level));
        self.spare = pool.min(self.total_cap().saturating_sub(held));
    }

    /// Vrai si la part de `member` contient un jeton ; `member` entre s'il n'y était pas.
    pub(crate) fn ready(&mut self, member: Member) -> bool {
        self.available(member) > 0
    }

    /// Jetons entiers de la part de `member` ; `member` entre s'il n'y était pas.
    pub(crate) fn available(&mut self, member: Member) -> u64 {
        self.join(member);
        self.level(member)
            .and_then(|level| level.checked_div(TOKEN))
            .unwrap_or(0)
    }

    /// Vrai si la part de `member` contient `millis` millièmes de jeton.
    pub(crate) fn has_millis(&mut self, member: Member, millis: u64) -> bool {
        self.join(member);
        self.level(member).is_some_and(|level| level >= millis)
    }

    /// Retire `millis` millièmes de jeton de la part de `member`.
    pub(crate) fn spend_millis(&mut self, member: Member, millis: u64) {
        for (held, level) in &mut self.members {
            if *held == member {
                *level = level.saturating_sub(millis);
            }
        }
        self.share_out(0);
    }

    pub(crate) fn spend(&mut self, member: Member) {
        self.spend_many(member, 1);
    }

    /// Retire `count` jetons à `member`, ou ce que sa part contient ; la part ainsi ouverte
    /// reprend le reste.
    pub(crate) fn spend_many(&mut self, member: Member, count: u64) {
        self.spend_millis(member, count.saturating_mul(TOKEN));
    }

    /// Retire `count` jetons à `member` ; ce que sa part ne contient pas est dû, et les
    /// remplissages le paient avant de rendre un jeton. La dette est celle du seau entier : n'a de
    /// sens qu'avec un seul membre.
    pub(crate) fn spend_owing(&mut self, member: Member, count: u64) {
        self.join(member);
        let cost = count.saturating_mul(TOKEN);
        let held = self.level(member).unwrap_or(0);
        self.owed = self.owed.saturating_add(cost.saturating_sub(held));
        self.spend_many(member, count);
    }

    /// Temps à écouler après le dernier remplissage pour que la part de `member` contienne un
    /// jeton, si personne ne dépense d'ici là et si les membres ne changent pas. `member` entre
    /// s'il n'y était pas.
    pub(crate) fn wait(&mut self, member: Member) -> Millis {
        self.wait_for(member, 1)
    }

    /// Comme [`Self::wait`], pour `count` jetons, au plus la contenance d'une part.
    pub(crate) fn wait_for(&mut self, member: Member, count: u64) -> Millis {
        self.join(member);
        let need = count
            .saturating_mul(TOKEN)
            .saturating_sub(self.level(member).unwrap_or(0));
        if need == 0 {
            return Millis(0);
        }
        let cap = self.share_cap();
        // Le remplissage va à parts égales à toutes les parts non pleines : celles qui ont moins
        // de place que `need` en prennent moins.
        let required = self.members.iter().fold(0_u64, |sum, (_, level)| {
            sum.saturating_add(cap.saturating_sub(*level).min(need))
        });
        Millis(
            required
                .saturating_add(self.owed)
                .saturating_sub(self.spare)
                .div_ceil(self.per_second.max(1)),
        )
    }
}

#[cfg(test)]
mod tests {
    use mx_core::Millis;
    use proptest::prelude::*;

    use super::{ShareBucket, TOKEN};
    use crate::engine::LinkId;

    const A: Option<LinkId> = Some(LinkId(1));
    const B: Option<LinkId> = Some(LinkId(2));

    /// Dépense tant que la part de `member` a un jeton, au plus `limit` fois.
    fn drain(bucket: &mut ShareBucket, member: Option<LinkId>, limit: u32) -> u32 {
        let mut taken = 0;
        for _ in 0..limit {
            if !bucket.ready(member) {
                break;
            }
            bucket.spend(member);
            taken += 1;
        }
        taken
    }

    #[test]
    fn the_largest_settings_and_the_longest_sleep_do_not_overflow() {
        let mut bucket = ShareBucket::new(u32::MAX, u32::MAX);
        bucket.join(A);
        bucket.join(B);
        bucket.refill(Millis(0));
        bucket.refill(Millis(u64::MAX));
        assert!(bucket.ready(A));
        assert_eq!(bucket.wait(B), Millis(0));
    }

    #[test]
    fn a_time_going_back_produces_nothing_and_is_not_counted_twice() {
        let mut bucket = ShareBucket::new(1, 1_000);
        bucket.refill(Millis(10));
        assert_eq!(drain(&mut bucket, A, 5), 1);
        bucket.refill(Millis(5));
        assert_eq!(drain(&mut bucket, A, 5), 0);
        // Depuis 10, non depuis 5.
        bucket.refill(Millis(10));
        assert_eq!(drain(&mut bucket, A, 5), 0);
        bucket.refill(Millis(11));
        assert_eq!(drain(&mut bucket, A, 5), 1);
    }

    #[test]
    fn what_is_taken_beyond_a_share_is_repaid_before_a_token_comes_back() {
        // Un jeton par milliseconde, deux d'avance.
        let mut bucket = ShareBucket::new(2, 1_000);
        bucket.join(A);
        bucket.refill(Millis(0));

        bucket.spend_owing(A, 2);
        assert_eq!(bucket.wait(A), Millis(1), "la part suffit : rien n'est dû");

        bucket.spend_owing(A, 3);
        assert_eq!(bucket.wait(A), Millis(4));
        assert_eq!(bucket.wait_for(A, 2), Millis(5));
        bucket.refill(Millis(3));
        assert!(!bucket.ready(A));
        bucket.refill(Millis(4));
        assert!(bucket.ready(A));
    }

    #[test]
    fn leaving_hands_the_share_back_to_the_others() {
        let mut bucket = ShareBucket::new(4, 1);
        bucket.join(A);
        bucket.join(B);
        bucket.leave(B);
        bucket.leave(B);
        assert_eq!(drain(&mut bucket, A, 9), 4);
    }

    #[test]
    fn a_share_smaller_than_one_token_holds_one() {
        let mut bucket = ShareBucket::new(2, 1_000);
        for member in [None, A, B] {
            bucket.join(member);
        }
        bucket.refill(Millis(0));
        bucket.refill(Millis(1_000));
        for member in [None, A, B] {
            assert_eq!(drain(&mut bucket, member, 9), 1);
        }
    }

    #[test]
    fn an_indivisible_rest_is_kept_for_the_next_refill() {
        // 1 millième par milliseconde pour trois parts : rien ne se perd.
        let mut bucket = ShareBucket::new(3, 1);
        let members = [None, A, B];
        for member in members {
            bucket.join(member);
        }
        for member in members {
            assert_eq!(drain(&mut bucket, member, 9), 1);
        }
        for millis in 0..=3 * TOKEN {
            bucket.refill(Millis(millis));
        }
        for member in members {
            assert_eq!(drain(&mut bucket, member, 9), 1);
        }
    }

    #[test]
    fn a_share_left_short_of_a_token_never_announces_a_zero_wait() {
        // 129 parts de 1 984 millièmes sur 256 000 : 64 millièmes ne tiennent dans aucune.
        let mut bucket = ShareBucket::new(256, 1_000);
        for rank in 0..129 {
            bucket.join(member(rank));
        }
        bucket.refill(Millis(0));
        bucket.refill(Millis(1_000_000));
        assert_eq!(drain(&mut bucket, A, 1), 1);

        let wait = bucket.wait(A);

        assert_eq!(wait == Millis(0), bucket.ready(A));
    }

    #[derive(Debug, Clone, Copy)]
    enum Step {
        Join(u32),
        Leave(u32),
        Spend(u32),
        Elapse(u64),
    }

    const MEMBERS: u32 = 140;

    fn step() -> impl Strategy<Value = Step> {
        prop_oneof![
            (0..MEMBERS).prop_map(Step::Join),
            (0..MEMBERS).prop_map(Step::Leave),
            (0..MEMBERS).prop_map(Step::Spend),
            (0..2_000_u64).prop_map(Step::Elapse),
        ]
    }

    fn member(rank: u32) -> Option<LinkId> {
        (rank > 0).then_some(LinkId(rank))
    }

    proptest! {
        /// Une dette ne se prend qu'à un seau d'un seul membre.
        #[test]
        fn a_debt_is_repaid_in_full_and_its_wait_is_exact(
            burst in 1_u32..10,
            rate in 1_u32..2_000,
            steps in proptest::collection::vec((0_u64..30, 0_u64..2_000), 1..40),
        ) {
            let mut bucket = ShareBucket::new(burst, rate);
            bucket.join(A);
            bucket.refill(Millis(0));
            let (mut millis, mut spent) = (0_u64, 0_u64);
            for (cost, time) in steps {
                millis += time;
                bucket.refill(Millis(millis));
                if bucket.ready(A) {
                    bucket.spend_owing(A, cost);
                    spent += cost;
                }
                prop_assert!(
                    spent * TOKEN + bucket.available(A) * TOKEN
                        <= u64::from(burst) * TOKEN + millis * u64::from(rate) + bucket.owed
                );
            }
            let wait = bucket.wait(A).0;
            if wait > 0 {
                bucket.refill(Millis(millis + wait - 1));
                prop_assert!(!bucket.ready(A));
            }
            bucket.refill(Millis(millis + wait));
            prop_assert!(bucket.ready(A));
        }

        #[test]
        fn the_bucket_never_creates_tokens_and_announces_each_wait_exactly(
            burst in prop_oneof![1_u32..10, 250_u32..260],
            rate in 1_u32..2_000,
            joined in prop_oneof![0..5_u32, 120..MEMBERS],
            steps in proptest::collection::vec(step(), 1..60),
            asked in 0..MEMBERS,
        ) {
            let mut bucket = ShareBucket::new(burst, rate);
            let (mut millis, mut spent) = (0_u64, 0_u64);
            bucket.refill(Millis(0));
            for rank in 0..joined {
                bucket.join(member(rank));
            }
            for step in steps {
                match step {
                    Step::Join(rank) => bucket.join(member(rank)),
                    Step::Leave(rank) => bucket.leave(member(rank)),
                    Step::Spend(rank) => {
                        spent += u64::from(drain(&mut bucket, member(rank), 1));
                    }
                    Step::Elapse(time) => {
                        millis += time;
                        bucket.refill(Millis(millis));
                    }
                }
                let held: u64 = bucket.members.iter().map(|(_, level)| level).sum();
                let reserve = u64::from(burst.max(MEMBERS)) * TOKEN;
                prop_assert!(held + bucket.spare <= bucket.total_cap());
                prop_assert!(
                    spent * TOKEN + held + bucket.spare <= reserve + millis * u64::from(rate)
                );
            }
            let asked = member(asked);
            let wait = bucket.wait(asked).0;
            if wait == 0 {
                prop_assert!(bucket.ready(asked));
            } else {
                let mut early = ShareBucket { members: bucket.members.clone(), ..bucket };
                early.refill(Millis(millis + wait - 1));
                prop_assert!(!early.ready(asked));
                bucket.refill(Millis(millis + wait));
                prop_assert!(bucket.ready(asked));
            }
        }
    }
}

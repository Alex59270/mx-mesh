/// Motif sentinelle écrit dans la zone de pile libre au démarrage.
pub const STACK_SENTINEL: u32 = 0xA5A5_5A5A;

/// Mesure de la profondeur maximale de pile par balayage sentinelle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StackWatermark {
    pub reserved_bytes: usize,
    pub used_bytes: usize,
    pub unused_bytes: usize,
    pub overflowed: bool,
}

/// Mesures brutes d'octets alloués sur le tas au cours d'une passe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeapSamples {
    pub base: usize,
    pub ingest_peak: usize,
    pub stable: usize,
    pub revoke_peak: usize,
    pub journal: usize,
}

/// Grandeurs nommées de mémoire (identiques à `tools/mesure-alloc`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeapMetrics {
    pub m_pic: usize,
    pub m_stable: usize,
    pub m_journal: usize,
    pub m_moteur: usize,
    pub m_transitoire: usize,
    pub m_recalc: usize,
}

/// Scanne la pile depuis son adresse la plus basse (`words[0]`) vers son sommet (`words[len-1]`)
/// et mesure l'occupation maximale atteinte depuis l'écriture du motif `sentinel`.
#[must_use]
pub fn scan_stack_watermark(words: &[u32], sentinel: u32) -> StackWatermark {
    let reserved_bytes = words.len().saturating_mul(4);
    let untouched_words = words.iter().take_while(|&&word| word == sentinel).count();
    let unused_bytes = untouched_words.saturating_mul(4);
    let used_bytes = reserved_bytes.saturating_sub(unused_bytes);
    let overflowed = !words.is_empty() && untouched_words == 0;
    StackWatermark {
        reserved_bytes,
        used_bytes,
        unused_bytes,
        overflowed,
    }
}

impl HeapMetrics {
    #[must_use]
    pub const fn from_samples(samples: HeapSamples) -> Self {
        let ingest_delta = samples.ingest_peak.saturating_sub(samples.base);
        let revoke_delta = samples.revoke_peak.saturating_sub(samples.base);
        let m_pic = if ingest_delta >= revoke_delta {
            ingest_delta
        } else {
            revoke_delta
        };
        let m_stable = samples.stable.saturating_sub(samples.base);
        let m_journal = samples.journal;
        let m_moteur = m_stable.saturating_sub(m_journal);
        let m_transitoire = m_pic.saturating_sub(m_stable);
        let m_recalc = revoke_delta.saturating_sub(m_stable);
        Self {
            m_pic,
            m_stable,
            m_journal,
            m_moteur,
            m_transitoire,
            m_recalc,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{scan_stack_watermark, HeapMetrics, HeapSamples, StackWatermark, STACK_SENTINEL};

    #[test]
    fn stack_watermark_detects_deepest_touched_word() {
        let mut stack = [STACK_SENTINEL; 16];
        // La pile Cortex-M descend des adresses hautes (fin du tableau) vers les basses (index 0).
        stack[10] = 0xDEAD_BEEF;
        stack[15] = 0x1234_5678;
        assert_eq!(
            scan_stack_watermark(&stack, STACK_SENTINEL),
            StackWatermark {
                reserved_bytes: 64,
                used_bytes: 24,
                unused_bytes: 40,
                overflowed: false,
            }
        );
    }

    #[test]
    fn stack_watermark_flags_overflow_when_bottom_word_is_touched() {
        let mut stack = [STACK_SENTINEL; 8];
        stack[0] = 0;
        let wm = scan_stack_watermark(&stack, STACK_SENTINEL);
        assert!(wm.overflowed);
        assert_eq!(wm.used_bytes, 32);
        assert_eq!(wm.unused_bytes, 0);
    }

    #[test]
    fn heap_metrics_match_mesure_alloc_definitions() {
        let metrics = HeapMetrics::from_samples(HeapSamples {
            base: 100,
            ingest_peak: 1_500,
            stable: 1_200,
            revoke_peak: 1_350,
            journal: 900,
        });
        assert_eq!(metrics.m_pic, 1_400);
        assert_eq!(metrics.m_stable, 1_100);
        assert_eq!(metrics.m_journal, 900);
        assert_eq!(metrics.m_moteur, 200);
        assert_eq!(metrics.m_transitoire, 300);
        assert_eq!(metrics.m_recalc, 150);
    }
}

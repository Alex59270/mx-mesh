//! Tas d'une file pleine de la façade `matrix` : 1 000 trames reçues en attente pour un voisin,
//! rangées comme elle le fait (la nouvelle entre avant que la plus ancienne sorte).

use std::collections::VecDeque;

use mx_ports::Frame;

const FRAMES: usize = 1_000;

pub(crate) fn report() {
    for size in [200, 1_200] {
        let before = crate::live();
        let mut queue = VecDeque::new();
        for _ in 0..2 * FRAMES {
            queue.push_back(Frame {
                bytes: vec![0; size],
            });
            if queue.len() > FRAMES {
                queue.pop_front();
            }
        }
        println!(
            "file de {} trames de {size} o : {} o ({} places)",
            queue.len(),
            crate::live() - before,
            queue.capacity()
        );
    }
}

#![no_main]

use std::io::BufReader;

use libfuzzer_sys::fuzz_target;
use mx_node::text::{LineReader, Reply};

// Le lecteur de lignes du mode texte : aucune panique, le même résultat quel que soit le découpage
// de l'entrée, au plus un résultat par ligne, et chaque rejet s'écrit sur une seule ligne.
fuzz_target!(|data: &[u8]| {
    let mut whole = LineReader::new(data);
    let mut pieces = LineReader::new(BufReader::with_capacity(7, data));
    let lines = data.iter().filter(|&&byte| byte == b'\n').count() + 1;
    for _ in 0..=lines {
        let read = whole.read_request().expect("lecture");
        assert_eq!(read, pieces.read_request().expect("lecture"));
        match read {
            None => return,
            Some(Err(rejection)) => {
                let line = Reply::from(rejection).to_line().expect("ligne");
                assert_eq!(line.find('\n'), Some(line.len() - 1));
            }
            Some(Ok(_)) => {}
        }
    }
    panic!("plus de résultats que de lignes");
});

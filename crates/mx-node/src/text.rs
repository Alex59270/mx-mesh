//! Mode texte : un objet JSON par ligne, pour un programme qui parle au nœud par ses entrée et
//! sortie standard.

mod line;
mod output;
mod reply;

pub use line::{
    Fault, LineNumber, LineReader, ReadRefusal, Rejection, RequestId, WriteRequest, MAX_ID_CHARS,
    MAX_LINE_BYTES,
};
pub use output::{OutputQueue, MAX_PENDING_BYTES};
pub use reply::{Data, ErrorReason, Origin, Refusal, Reply};

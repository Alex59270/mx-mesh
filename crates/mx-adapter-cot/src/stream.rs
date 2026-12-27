//! Découpe d'un flux en événements.
//!
//! Chaque octet est examiné une fois, à son arrivée. La fin d'une balise est celle
//! qu'[`ElementParser`] de quick-xml lui donne, et la lecture de l'événement vérifie ensuite
//! que quick-xml le voit finir au même endroit.
//!
//! Dès qu'un événement dépasse [`MAX_EVENT_LEN`] octets, la découpe continue de la même façon
//! en n'en gardant que les derniers octets. Il n'est pas relu : les noms de ses balises ne sont
//! pas comparés et quick-xml ne confirme pas sa fin.

use quick_xml::events::Event;
use quick_xml::parser::{ElementParser, Parser};
use quick_xml::Reader;

use crate::{ConnectionId, CotObservation, EventError};

/// Longueur maximale d'un événement, de `<event` à la fin de sa dernière balise, et d'une
/// déclaration XML, en octets.
pub const MAX_EVENT_LEN: usize = 16_384;

/// Derniers octets gardés d'un événement sauté. La découpe ne regarde jamais plus loin :
/// `<![CDATA[]]>`, le plus long des balisages dont elle mesure la longueur, en fait autant.
const TAIL: usize = 12;

/// Pourquoi la suite du flux ne peut plus être lue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum StreamError {
    /// Un événement trop grand ne ferme pas le flux : voir [`EventError::TooLarge`].
    #[error("déclaration XML de plus de {MAX_EVENT_LEN} octets")]
    TooLarge,
    #[error("DTD")]
    Dtd,
    /// Entre deux événements, seuls les blancs, la déclaration XML et `<event` sont admis.
    #[error("texte ou balisage hors d'un événement")]
    OutsideEvent,
    #[error("déclaration XML illisible ou d'un encodage autre que l'UTF-8")]
    Encoding,
    #[error("balisage dont la fin est ambiguë")]
    Ambiguous,
}

/// Refus d'un événement, après lequel la lecture continue, ou du flux, après lequel la
/// connexion est à fermer. Ces deux cas sont les seuls.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("événement refusé : {0}")]
    Event(#[from] EventError),
    #[error("flux refusé : {0}")]
    Stream(#[from] StreamError),
}

/// Où en est la découpe, quand le tampon n'est pas vide.
#[derive(Debug)]
enum State {
    /// Début de balisage hors d'un événement : `<event` ou `<?xml`.
    Head,
    Declaration,
    /// Dans un événement, hors de tout balisage.
    Content,
    /// Un `<` dans un événement, la suite est à venir.
    Markup,
    Tag {
        parser: ElementParser,
        closing: bool,
    },
    Instruction,
    /// Un `<!` qui ouvre un commentaire ou un CDATA.
    Bang,
    Comment,
    CData,
}

/// Lecteur du flux CoT d'une connexion. Il garde au plus un événement en cours.
#[derive(Debug)]
pub struct CotStream {
    connection: ConnectionId,
    state: State,
    /// L'événement ou la déclaration en cours, [`TAIL`] octets au plus si `skipping`.
    buffer: Vec<u8>,
    /// L'événement en cours est trop grand : il est découpé sans être relu.
    skipping: bool,
    /// Position dans `buffer` du `<` du balisage en cours.
    markup: usize,
    /// Éléments ouverts.
    depth: usize,
    closed: bool,
    examined: u64,
}

impl CotStream {
    #[must_use]
    pub fn new(connection: ConnectionId) -> Self {
        Self {
            connection,
            state: State::Head,
            buffer: Vec::new(),
            skipping: false,
            markup: 0,
            depth: 0,
            closed: false,
            examined: 0,
        }
    }

    /// Prend les octets reçus et rend, dans l'ordre, les événements qu'ils terminent : une
    /// observation ou un refus. La coupure des octets entre les appels ne change rien. Après un
    /// [`Refusal::Stream`], toujours le dernier rendu, plus rien ne sort.
    ///
    /// Un événement de plus de [`MAX_EVENT_LEN`] octets donne un seul [`Refusal::Event`], dès
    /// l'octet en trop, puis il est sauté jusqu'à sa fin. Ses balises ne sont que comptées : des
    /// noms mal appariés ne s'y voient pas. Une DTD ou un `<!` illisible y ferme encore le flux,
    /// après ce premier refus.
    ///
    /// Une observation dit seulement que l'événement est lisible et ses champs dans leurs
    /// bornes : ni qu'il n'est pas expiré, ni qu'il est plus récent que le précédent, ni qui l'a
    /// émis, ni que son XML est en tout point conforme : sont contrôlés l'imbrication, les
    /// attributs, les caractères, les références et les noms ASCII. Un événement dont la fin
    /// n'est pas arrivée ne donne rien, sans refus, même si la connexion se ferme, sauf le refus
    /// déjà rendu s'il est trop grand.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Result<CotObservation, Refusal>> {
        let mut output = Vec::new();
        for &byte in bytes {
            if self.closed {
                break;
            }
            // Une déclaration trop grande, elle, ferme le flux : voir `step`.
            if self.buffer.len() >= MAX_EVENT_LEN && !matches!(self.state, State::Declaration) {
                self.skip();
                output.push(Err(EventError::TooLarge.into()));
            }
            let read = match self.step(byte) {
                Ok(false) => continue,
                Ok(true) if self.skipping => {
                    self.skipping = false;
                    self.buffer.clear();
                    continue;
                }
                Ok(true) => {
                    self.count(self.buffer.len());
                    let read = crate::event::parse(&self.buffer, &self.connection);
                    self.buffer.clear();
                    read
                }
                Err(error) => Err(error.into()),
            };
            if matches!(read, Err(Refusal::Stream(_))) {
                self.closed = true;
                self.buffer = Vec::new();
            }
            output.push(read);
        }
        output
    }

    /// Vrai après un refus du flux : la connexion est à fermer.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Octets gardés en attendant la suite, [`MAX_EVENT_LEN`] au plus, et 12 au plus pendant le
    /// saut d'un événement trop grand.
    #[must_use]
    pub fn buffered_len(&self) -> usize {
        self.buffer.len()
    }

    /// Octets examinés depuis la création : une fois par la découpe à leur arrivée, puis une
    /// fois à la lecture de l'événement ou de la déclaration qu'ils complètent. Un événement
    /// sauté n'est pas lu. Deux fois les octets reçus au plus.
    #[must_use]
    pub fn examined_bytes(&self) -> u64 {
        self.examined
    }

    fn count(&mut self, bytes: usize) {
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.examined = self.examined.saturating_add(bytes);
    }

    /// Abandonne la lecture de l'événement en cours et libère son tampon.
    fn skip(&mut self) {
        let excess = self.buffer.len().saturating_sub(TAIL);
        self.buffer = self.buffer.split_off(excess);
        self.markup = self.markup.saturating_sub(excess);
        self.skipping = true;
    }

    /// Avance d'un octet. `Ok(true)` : la racine vient de se fermer.
    fn step(&mut self, byte: u8) -> Result<bool, StreamError> {
        self.count(1);
        // Tampon vide : on est entre deux événements.
        if self.buffer.is_empty() {
            match byte {
                b' ' | b'\t' | b'\r' | b'\n' => return Ok(false),
                b'<' => self.state = State::Head,
                _ => return Err(StreamError::OutsideEvent),
            }
            self.buffer.push(byte);
            return Ok(false);
        }
        if self.buffer.len() >= MAX_EVENT_LEN {
            return Err(StreamError::TooLarge);
        }
        self.buffer.push(byte);
        if self.skipping && self.buffer.len() > TAIL {
            self.buffer.remove(0);
            self.markup = self.markup.saturating_sub(1);
        }
        match self.state {
            State::Head => return self.head(byte),
            State::Declaration => {
                if self.buffer.ends_with(b"?>") {
                    self.count(self.buffer.len());
                    if !declares_utf8(&self.buffer) {
                        return Err(StreamError::Encoding);
                    }
                    self.buffer.clear();
                }
            }
            State::Content => {
                if byte == b'<' {
                    self.markup = self.buffer.len().saturating_sub(1);
                    self.state = State::Markup;
                }
            }
            State::Markup => match byte {
                b'!' => self.state = State::Bang,
                b'?' => self.state = State::Instruction,
                _ => return Ok(self.tag(byte, ElementParser::Outside, byte == b'/')),
            },
            State::Tag { parser, closing } => return Ok(self.tag(byte, parser, closing)),
            State::Instruction => self.end_markup(b"?>", 3),
            State::Bang => self.bang()?,
            // `<!---->` et `<![CDATA[]]>` sont les plus courts.
            State::Comment => self.end_markup(b"-->", 7),
            State::CData => self.end_markup(b"]]>", 12),
        }
        Ok(false)
    }

    fn head(&mut self, byte: u8) -> Result<bool, StreamError> {
        let head = self.buffer.as_slice();
        let blank = matches!(byte, b' ' | b'\t' | b'\r' | b'\n');
        if b"<event".starts_with(head) || b"<?xml".starts_with(head) || head == b"<!" {
            return Ok(false);
        }
        if head.len() == 7 && head.starts_with(b"<event") && (blank || matches!(byte, b'/' | b'>'))
        {
            self.depth = 0;
            return Ok(self.tag(byte, ElementParser::Outside, false));
        }
        if head.len() == 6 && head.starts_with(b"<?xml") && (blank || byte == b'?') {
            self.state = State::Declaration;
            return Ok(false);
        }
        Err(match head {
            [b'<', b'!', b'D' | b'd'] => StreamError::Dtd,
            _ => StreamError::OutsideEvent,
        })
    }

    /// Un octet d'une balise. `true` : elle ferme la racine.
    fn tag(&mut self, byte: u8, mut parser: ElementParser, closing: bool) -> bool {
        if parser.feed(&[byte]).is_none() {
            self.state = State::Tag { parser, closing };
            return false;
        }
        if closing {
            self.depth = self.depth.saturating_sub(1);
        } else if !self.buffer.ends_with(b"/>") {
            self.depth = self.depth.saturating_add(1);
        }
        let complete = self.depth == 0;
        self.state = if complete {
            State::Head
        } else {
            State::Content
        };
        complete
    }

    /// Revient au contenu si le balisage en cours, d'au moins `shortest` octets, finit par `end`.
    fn end_markup(&mut self, end: &[u8], shortest: usize) {
        if self.buffer.len().saturating_sub(self.markup) >= shortest && self.buffer.ends_with(end) {
            self.state = State::Content;
        }
    }

    fn bang(&mut self) -> Result<(), StreamError> {
        match self.buffer.get(self.markup..).unwrap_or_default() {
            b"<!--" => self.state = State::Comment,
            b"<![CDATA[" => self.state = State::CData,
            open if b"<!--".starts_with(open) || b"<![CDATA[".starts_with(open) => {}
            [b'<', b'!', b'D' | b'd'] => return Err(StreamError::Dtd),
            _ => return Err(StreamError::Ambiguous),
        }
        Ok(())
    }
}

/// La déclaration annonce l'UTF-8 ou aucun encodage.
fn declares_utf8(declaration: &[u8]) -> bool {
    let Ok(declaration) = std::str::from_utf8(declaration) else {
        return false;
    };
    let Ok(Event::Decl(declaration)) = Reader::from_str(declaration).read_event() else {
        return false;
    };
    match declaration.encoding() {
        None => true,
        Some(Ok(encoding)) => encoding.eq_ignore_ascii_case("utf-8"),
        Some(Err(_)) => false,
    }
}

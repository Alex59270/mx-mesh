//! Ce que la poignée de main Noise doit à l'hôte : clé X25519 du lien, aléa et identité.

use alloc::boxed::Box;

use hkdf::Hkdf;
use mx_core::NodeId;
use mx_crypto::{attest_link_key, LinkPublicKey, LINK_ATTESTATION_LEN};
use mx_ports::Signer;
use sha2::Sha256;
use snow::params::{CipherChoice, DHChoice, HashChoice, NoiseParams};
use snow::resolvers::{CryptoResolver, DefaultResolver};
use snow::types::{Cipher, Dh, Hash, Random};
use snow::{Builder, HandshakeState};
use zeroize::{Zeroize, Zeroizing};

use crate::cipher::LinkCipher;

const PROTOCOL: &str = "Noise_XX_25519_AESGCM_SHA256";
const PROLOGUE_CONTEXT: &[u8; 16] = b"mx/v1/link-noise";
const REPLY_CONTEXT: &[u8] = b"mx/v1/link-reply";

/// Les 32 octets d'un secret de poignée de main, sur le tas : le déplacer ne les copie pas.
pub(crate) type Draw = Box<Zeroizing<[u8; 32]>>;

/// La clé éphémère de la réponse à `request` sous `secret` : la même demande et le même secret
/// rendent la même clé. `None` si HKDF refuse la longueur demandée, ce qu'il ne fait pas pour
/// 32 octets.
pub(crate) fn reply_key(secret: &Draw, request: &[u8]) -> Option<Draw> {
    let mut key: Draw = Box::new(Zeroizing::new([0; 32]));
    Hkdf::<Sha256>::new(None, secret.as_slice())
        .expand_multi_info(&[REPLY_CONTEXT, request], key.as_mut_slice())
        .ok()?;
    Some(key)
}

/// Aléa fourni par l'hôte : 32 o pour le mode `noise` (la clé éphémère d'une demande, ou le
/// secret d'où sont dérivées celles des réponses), 16 o pour le préfixe d'une ouverture
/// XChaCha20-Poly1305.
pub trait Entropy {
    /// Remplit `dest` d'aléa cryptographique.
    ///
    /// L'hôte garantit que cet aléa ne se répète jamais, redémarrage compris : le lien ne peut
    /// pas le vérifier, et une répétition annule la protection du lien.
    ///
    /// # Errors
    /// [`EntropyError`] si l'aléa n'est pas disponible.
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("aléa indisponible")]
pub struct EntropyError;

/// Clé privée X25519 de longue durée, dédiée aux liens.
///
/// Cette valeur est effacée à la destruction, pas la copie de l'appelant ni celles que fait
/// `snow`, qui n'efface pas les siennes : [`NoiseIdentity::new`] et chaque état de poignée de
/// main construit (demande, réponse, troisième message essayé) laissent en mémoire une copie de cette
/// clé.
#[derive(Clone)]
pub struct LinkKey(Zeroizing<[u8; 32]>);

impl LinkKey {
    #[must_use]
    pub fn new(mut bytes: [u8; 32]) -> Self {
        let key = Self(Zeroizing::new(bytes));
        bytes.zeroize();
        key
    }
}

impl core::fmt::Debug for LinkKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("LinkKey(..)")
    }
}

/// Ce qu'un nœud présente à ses voisins : sa clé de lien et l'attestation de celle-ci.
#[derive(Debug, Clone)]
pub struct NoiseIdentity {
    key: LinkKey,
    node: NodeId,
    attestation: [u8; LINK_ATTESTATION_LEN],
}

impl NoiseIdentity {
    /// Signe une fois l'attestation de `key` ; `signer` n'est plus sollicité ensuite.
    ///
    /// `None` ne se produit pas : X25519 est toujours disponible.
    #[must_use]
    pub fn new(key: LinkKey, signer: &impl Signer) -> Option<Self> {
        let mut dh = DefaultResolver.resolve_dh(&DHChoice::Curve25519)?;
        dh.set(key.0.as_slice());
        let public = LinkPublicKey(<[u8; 32]>::try_from(dh.pubkey()).ok()?);
        Some(Self {
            key,
            node: NodeId(signer.public_key().0),
            attestation: attest_link_key(public, signer),
        })
    }

    /// La même identité de nœud, présentant l'attestation de `other`.
    #[cfg(test)]
    pub(crate) fn with_attestation_of(mut self, other: &Self) -> Self {
        self.attestation = other.attestation;
        self
    }

    pub(crate) fn node(&self) -> NodeId {
        self.node
    }

    pub(crate) fn attestation(&self) -> &[u8; LINK_ATTESTATION_LEN] {
        &self.attestation
    }

    /// L'état de départ d'une poignée de main entre `initiator` et `responder`, avec `ephemeral`
    /// pour seul aléa. `ephemeral` passe par la pile : des copies peuvent y rester.
    pub(crate) fn start(
        &self,
        initiator: NodeId,
        responder: NodeId,
        ephemeral: Zeroizing<[u8; 32]>,
    ) -> Option<Box<HandshakeState>> {
        let mut prologue = [0; 80];
        let (context, nodes) = prologue.split_at_mut(PROLOGUE_CONTEXT.len());
        context.copy_from_slice(PROLOGUE_CONTEXT);
        let (first, second) = nodes.split_at_mut(32);
        first.copy_from_slice(&initiator.0);
        second.copy_from_slice(&responder.0);

        let params: NoiseParams = PROTOCOL.parse().ok()?;
        let builder = Builder::with_resolver(params, Box::new(HostResolver(ephemeral)))
            .local_private_key(self.key.0.as_slice())
            .ok()?
            .prologue(&prologue)
            .ok()?;
        let state = if initiator == self.node {
            builder.build_initiator()
        } else {
            builder.build_responder()
        };
        state.ok().map(Box::new)
    }
}

/// Les primitives de `snow`, sauf le chiffre, qui est celui du lien, et l'aléa : la seule clé
/// éphémère donnée à [`NoiseIdentity::start`], tirée par l'hôte pour une demande, dérivée pour une
/// réponse.
struct HostResolver(Zeroizing<[u8; 32]>);

impl CryptoResolver for HostResolver {
    fn resolve_rng(&self) -> Option<Box<dyn Random>> {
        Some(Box::new(Drawn(Some(self.0.clone()))))
    }

    fn resolve_dh(&self, choice: &DHChoice) -> Option<Box<dyn Dh>> {
        DefaultResolver.resolve_dh(choice)
    }

    fn resolve_hash(&self, choice: &HashChoice) -> Option<Box<dyn Hash>> {
        DefaultResolver.resolve_hash(choice)
    }

    /// Le seul chiffre de la suite, et non celui de `snow`, qui n'efface pas sa clé.
    fn resolve_cipher(&self, choice: &CipherChoice) -> Option<Box<dyn Cipher>> {
        let CipherChoice::AESGCM = choice else {
            return None;
        };
        Some(Box::<LinkCipher>::default())
    }
}

/// Rend les 32 octets une seule fois, puis échoue.
struct Drawn(Option<Zeroizing<[u8; 32]>>);

impl Random for Drawn {
    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), snow::Error> {
        let bytes = self.0.take().ok_or(snow::Error::Rng)?;
        if dest.len() != bytes.len() {
            return Err(snow::Error::Rng);
        }
        dest.copy_from_slice(bytes.as_slice());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use alloc::format;

    use super::*;

    #[test]
    fn the_drawn_bytes_serve_one_time_and_only_for_32_bytes() {
        let resolver = HostResolver(Zeroizing::new([7; 32]));
        let mut drawn = resolver.resolve_rng().unwrap();
        let mut first = [0; 32];
        assert_eq!(drawn.try_fill_bytes(&mut first), Ok(()));
        assert_eq!(first, [7; 32]);
        assert_eq!(drawn.try_fill_bytes(&mut [0; 32]), Err(snow::Error::Rng));
        for len in [0, 31, 33] {
            let mut other = resolver.resolve_rng().unwrap();
            let mut dest = [0; 33];
            assert_eq!(
                other.try_fill_bytes(&mut dest[..len]),
                Err(snow::Error::Rng),
                "{len}"
            );
        }
    }

    #[test]
    fn only_the_cipher_of_the_suite_is_resolved() {
        let resolver = HostResolver(Zeroizing::new([7; 32]));
        let cipher = resolver.resolve_cipher(&CipherChoice::AESGCM).unwrap();
        assert_eq!(cipher.name(), "AESGCM");
        assert!(resolver.resolve_cipher(&CipherChoice::ChaChaPoly).is_none());
    }

    #[test]
    fn debug_shows_no_key_byte() {
        assert_eq!(format!("{:?}", LinkKey::new([7; 32])), "LinkKey(..)");
    }
}

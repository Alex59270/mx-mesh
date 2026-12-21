//! Opérations de test : scellées puis ouvertes par `mx-crypto`, jamais construites à la main.

use mx_core::{Hlc, Operation, Priority, PublicKey, Value, VerifiedOp};
use mx_crypto::{author_fingerprint, key_fingerprint, open, seal, Ed25519Signer, SealError};

/// Clés publiques des graines `[octet; 32]`, calculées à part avec `cryptography` : un
/// signataire de la mauvaise graine ferait échouer `seal`.
pub(crate) const ADMIN_A: Key = Key(
    0xa1,
    "bc7cbcb5636375fa1d82434d466724d92377f53b980695dd49d26d0ce12205a5",
);
pub(crate) const ADMIN_B: Key = Key(
    0xa2,
    "65e8f9b0bc6eae124169f0576f97362d295a8cf5f770b45e14357ce647d33eec",
);
pub(crate) const ADMIN_C: Key = Key(
    0xa3,
    "acf12b4acc1c660a8326aed34039efb728a5e496488240f50a932ab7aba51751",
);
pub(crate) const ADMIN_D: Key = Key(
    0xa4,
    "a0a0c227d8a1254393590789c18060efeaa0937196a6b7bdb7061841907975a7",
);
pub(crate) const NODE: Key = Key(
    0x01,
    "8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c",
);
pub(crate) const OTHER_NODE: Key = Key(
    0x02,
    "8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394",
);
pub(crate) const OUTSIDER: Key = Key(
    0xee,
    "814722de71c5b14e748dff322ae7f7c415cee558766495292cd6c4c0a6a9df28",
);
pub(crate) const NODE_C: Key = Key(
    0x03,
    "ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d1",
);
pub(crate) const NODE_D: Key = Key(
    0x04,
    "ca93ac1705187071d67b83c7ff0efe8108e8ec4530575d7726879333dbdabe7c",
);

/// Les huit points d'ordre faible d'Ed25519.
pub(crate) const WEAK_KEYS: [&str; 8] = [
    "0100000000000000000000000000000000000000000000000000000000000000",
    "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000080",
    "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
    "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
    "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
    "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc85",
];

/// Graine et clé publique en hexadécimal.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Key(pub(crate) u8, pub(crate) &'static str);

impl Key {
    pub(crate) fn public(self) -> PublicKey {
        public_key(self.1)
    }
}

pub(crate) fn hex_bytes(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hexadécimal"))
        .collect()
}

pub(crate) fn public_key(hex: &str) -> PublicKey {
    PublicKey(hex_bytes(hex).try_into().expect("32 octets"))
}

/// Empreinte de `key` en 16 hexadécimaux minuscules.
pub(crate) fn fingerprint_hex(key: &PublicKey) -> String {
    key_fingerprint(key).to_string()
}

/// Nom de registre de `key` dans `theatre` : `/{théâtre}/_mx/state/key/{empreinte}`.
pub(crate) fn name(theatre: &str, key: &PublicKey) -> String {
    format!("/{theatre}/_mx/state/key/{}", fingerprint_hex(key))
}

/// Contenu d'un enrôlement : `{0: 0, 2: clé}`.
pub(crate) fn enrol_payload(key: &PublicKey) -> Vec<u8> {
    mx_registry::enrolment_payload(key).expect("contenu d'enrôlement encodable")
}

/// Contenu brut `{0: 0, 2: clé, 3: expires_at}` d'un enrôlement avec expiration.
pub(crate) fn enrol_payload_expiring(key: &PublicKey, expires_at: u64) -> Vec<u8> {
    let mut content = mx_core::Map::new();
    content.insert(Value::Unsigned(0), Value::Unsigned(0));
    content.insert(Value::Unsigned(2), Value::Bytes(key.0.to_vec()));
    content.insert(Value::Unsigned(3), Value::Unsigned(expires_at));
    Value::Map(content).encode().expect("contenu encodable")
}

/// Une opération de registre que l'on peut dégrader champ par champ.
pub(crate) struct Draft {
    pub(crate) name: String,
    pub(crate) priority: Priority,
    pub(crate) payload: Vec<u8>,
    pub(crate) hlc: u64,
    pub(crate) parents: Vec<mx_core::OpId>,
}

pub(crate) fn enrolment(target: Key) -> Draft {
    enrolment_of(&target.public())
}

pub(crate) fn enrolment_of(key: &PublicKey) -> Draft {
    Draft {
        name: name("t1", key),
        priority: Priority::Flash,
        payload: enrol_payload(key),
        hlc: 1_000,
        parents: Vec::new(),
    }
}

pub(crate) fn enrolment_expiring(target: Key, expires_at: u64) -> Draft {
    enrolment_of_expiring(&target.public(), expires_at)
}

pub(crate) fn enrolment_of_expiring(key: &PublicKey, expires_at: u64) -> Draft {
    Draft {
        payload: enrol_payload_expiring(key, expires_at),
        ..enrolment_of(key)
    }
}

/// Registre du théâtre `t1` aux deux clés d'administration `ADMIN_A` et `ADMIN_B`.
pub(crate) fn registry() -> mx_registry::Registry {
    mx_registry::Registry::new("t1", [ADMIN_A.public(), ADMIN_B.public()]).expect("théâtre valide")
}

pub(crate) fn authorized(registry: &mx_registry::Registry, key: Key, hlc: u64) -> bool {
    registry.is_authorized(&key.public(), Hlc::from_raw(hlc))
}

/// Révocation de `target` : `{0: 1, 1: horizon, 2: clé}`.
pub(crate) fn revocation(target: Key, horizon: u64) -> Draft {
    revocation_of(&target.public(), horizon)
}

pub(crate) fn revocation_of(key: &PublicKey, horizon: u64) -> Draft {
    let payload = mx_registry::revocation_payload(key, Hlc::from_raw(horizon))
        .expect("contenu de révocation encodable");
    Draft {
        payload,
        ..enrolment_of(key)
    }
}

/// Nom d'entité ACL de `key` dans `theatre` : `/{théâtre}/_mx/state/acl/{empreinte}`.
pub(crate) fn acl_name(theatre: &str, key: &PublicKey) -> String {
    format!("/{theatre}/_mx/state/acl/{}", fingerprint_hex(key))
}

/// Contenu brut d'un octroi ACL : `{0: 2, 2: clé cible, 3: préfixe}`.
pub(crate) fn acl_grant_payload_of(key: &PublicKey, prefix: &str) -> Vec<u8> {
    let mut content = mx_core::Map::new();
    content.insert(Value::Unsigned(0), Value::Unsigned(2));
    content.insert(Value::Unsigned(2), Value::Bytes(key.0.to_vec()));
    content.insert(Value::Unsigned(3), Value::Text(prefix.to_owned()));
    Value::Map(content).encode().expect("contenu encodable")
}

/// Contenu brut d'un retrait ACL : `{0: 3, 1: horizon, 2: clé cible, 3: préfixe}`.
pub(crate) fn acl_retraction_payload_of(key: &PublicKey, prefix: &str, horizon: u64) -> Vec<u8> {
    let mut content = mx_core::Map::new();
    content.insert(Value::Unsigned(0), Value::Unsigned(3));
    content.insert(Value::Unsigned(1), Value::Unsigned(horizon));
    content.insert(Value::Unsigned(2), Value::Bytes(key.0.to_vec()));
    content.insert(Value::Unsigned(3), Value::Text(prefix.to_owned()));
    Value::Map(content).encode().expect("contenu encodable")
}

pub(crate) fn acl_grant(target: Key, prefix: &str) -> Draft {
    acl_grant_of(&target.public(), prefix)
}

pub(crate) fn acl_grant_of(key: &PublicKey, prefix: &str) -> Draft {
    Draft {
        name: acl_name("t1", key),
        payload: acl_grant_payload_of(key, prefix),
        ..enrolment_of(key)
    }
}

pub(crate) fn acl_retraction(target: Key, prefix: &str, horizon: u64) -> Draft {
    acl_retraction_of(&target.public(), prefix, horizon)
}

pub(crate) fn acl_retraction_of(key: &PublicKey, prefix: &str, horizon: u64) -> Draft {
    Draft {
        payload: acl_retraction_payload_of(key, prefix, horizon),
        ..acl_grant_of(key, prefix)
    }
}

impl Draft {
    pub(crate) fn at(self, hlc: u64) -> Self {
        Self { hlc, ..self }
    }

    pub(crate) fn at_hlc(self, hlc: Hlc) -> Self {
        Self {
            hlc: hlc.to_raw(),
            ..self
        }
    }

    /// Scellée par `author`, ouverte par `mx-crypto`.
    pub(crate) fn signed_by(self, author: Key) -> VerifiedOp {
        let signer = Ed25519Signer::from_seed([author.0; 32]);
        let op = Operation::new(
            self.name.parse().expect("nom conforme"),
            self.parents,
            Hlc::from_raw(self.hlc),
            author.public(),
            self.priority,
            self.payload,
        )
        .expect("opération valide");
        let envelope = seal(&op, &signer).expect("auteur du signataire");
        open(envelope).expect("signature valide")
    }
}

/// Graine et clé publique d'une clé fabriquée par `colliding_pair`.
pub(crate) struct Seeded {
    pub(crate) seed: [u8; 32],
    pub(crate) public: PublicKey,
}

fn seeded(counter: u64) -> Seeded {
    let mut seed = [0; 32];
    seed[..8].copy_from_slice(&counter.to_le_bytes());
    let signer = Ed25519Signer::from_seed(seed);
    // Refuser de sceller l'opération d'un autre auteur révèle la clé du signataire, sans
    // passer par le trait `Signer` que ce crate n'a pas le droit de dépendre.
    let stranger = Operation::new(
        "/t1/cell/state/thing/a".parse().expect("nom conforme"),
        Vec::new(),
        Hlc::from_raw(0),
        PublicKey([0; 32]),
        Priority::Routine,
        Vec::new(),
    )
    .expect("state sans parent");
    let Err(SealError::AuthorMismatch { signer: public, .. }) = seal(&stranger, &signer) else {
        unreachable!("l'auteur nul n'est jamais le signataire");
    };
    Seeded { seed, public }
}

/// Deux clés distinctes de même empreinte d'auteur de 4 octets, trouvées par recherche
/// d'anniversaire sur des graines successives : environ 2^16 essais, toujours les mêmes.
pub(crate) fn colliding_pair() -> &'static (Seeded, Seeded) {
    static PAIR: std::sync::OnceLock<(Seeded, Seeded)> = std::sync::OnceLock::new();
    PAIR.get_or_init(|| {
        let mut seen = std::collections::HashMap::new();
        for counter in 0_u64.. {
            let key = seeded(counter);
            if let Some(earlier) = seen.insert(author_fingerprint(&key.public), counter) {
                return (seeded(earlier), key);
            }
        }
        unreachable!("la recherche ne s'arrête qu'en trouvant")
    })
}

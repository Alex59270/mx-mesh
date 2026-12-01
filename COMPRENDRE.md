# Comprendre mx

> Point d'entrée pour un nouveau collaborateur : ce que fait le projet, pourquoi, avec quelles
> technologies, et dans quel ordre lire le reste. Les documents de référence font foi en cas
> d'écart : décisions (`docs/DECISIONS.md`), plan (`docs/PLAN.md`), format
> (`docs/FORMAT.md`, à venir en tranche 2).

## 1. En une phrase

`mx` permet à des machines (des **nœuds**) de partager des données de façon **fiable et
vérifiable** sur un **réseau très dégradé** : lent, souvent coupé, sans serveur central, où un
appareil peut être perdu ou capturé.

Image : chaque nœud tient un carnet de bord partagé. Chaque ligne est signée par son auteur.
Quand deux nœuds se retrouvent après une coupure, ils comparent leurs carnets et n'échangent
que ce qui manque.

## 2. Le problème

Hypothèses de dimensionnement (`docs/ARCHITECTURE.md` §2) :

| Contrainte | Valeur |
|---|---|
| Débit | de 1 kbit/s à quelques Mbit/s, asymétrique |
| Taille d'un paquet pour mx | **200 octets** (« budget de trame ») |
| Coupures | de quelques secondes à plusieurs jours |
| Topologie | maillée, changeante, sans nœud central |
| Horloges | dérive de plusieurs secondes, pas de NTP garanti |
| Menace | un nœud peut être capturé et sa clé volée |

Les outils habituels (bases synchronisées, files de messages) supposent un serveur joignable
ou des paquets de plusieurs kilo-octets. mx vise ce qui reste quand on n'a ni l'un ni l'autre.

**Hors périmètre, définitivement** : aucune logique de contrôle d'armes ni de décision
d'engagement. La classe de données `order` existe mais est vide et rejetée (D-011).

## 3. Les idées clés

| Idée | En clair | Technologie | Où dans le code |
|---|---|---|---|
| **Nom d'entité** | Chaque donnée a une adresse : `/théâtre/cellule/classe/type/id` | — | `crates/mx-core/src/lib.rs` (`EntityName`) |
| **Classe** | `obs` : seule la dernière valeur compte (une position) ; `state` : ne doit jamais être perdue ; `order` : interdite | — | `DataClass` |
| **Opération** | Une écriture signée : la ligne du carnet | — | `crates/mx-core/src/operation.rs` |
| **Empreinte (OpId)** | Identifiant calculé à partir du contenu, jamais transmis, donc infalsifiable | SHA-256 (D-087 ; BLAKE3 en tranche 1) | `crates/mx-crypto/src/unit.rs` |
| **Signature** | Prouve qui a écrit ; personne ne peut écrire au nom d'un autre | Ed25519, `verify_strict` | `crates/mx-crypto/src/unit.rs`, `signer.rs` |
| **Forme canonique** | Une seule façon d'encoder une opération, sinon deux nœuds calculeraient deux empreintes | CBOR canonique (RFC 8949) | `crates/mx-core/src/value.rs` |
| **Lot** | On signe une fois la racine d'un arbre d'empreintes au lieu de signer chaque opération | Arbre de Merkle (RFC 9162) | `crates/mx-crypto/src/merkle.rs`, `batch.rs` |
| **Horloge logique** | Ordonne les événements même si les horloges dérivent ; ce n'est pas une preuve de date | HLC (horloge logique hybride) | `crates/mx-core/src/hlc.rs` |
| **Registre de clés** | Liste des clés autorisées : enrôlements et révocations signés par des clés d'administration | Ensemble croissant (CRDT simple) | `crates/mx-registry/src/lib.rs` |
| **Horizon de révocation** | Après capture d'une clé, ses écritures antérieures à un instant restent valides, les suivantes sont rejetées partout | — | `mx-registry` (D-028) |
| **Journal causal** | Chaque `state` cite les écritures qu'il connaissait : on sait qui a écrit après qui | DAG par entité | `mx-dag` (tranche 3) |
| **Fusion sans conflit** | Deux écritures concurrentes se fusionnent pareil sur tous les nœuds | CRDT (LWW, OR-map, OR-set par deltas) | `mx-crdt` (tranche 4) |
| **Priorités** | `Flash` > `Immediate` > `Routine` : l'urgent passe d'abord | Priorité stricte avec réserve | `mx-sched` (tranche 5) |
| **Garde** | Des nœuds « gardiens » conservent et réémettent les `state` : une donnée ne meurt pas avec son auteur | Garde par k gardiens | `mx-custody` (tranches 5 à 7) |
| **Rattrapage** | Après une coupure, on compare des résumés de plages pour trouver vite les différences | Réconciliation par plages | `mx-sync` (tranche 6) |
| **Compression du fil** | Sur le fil, l'auteur, les parents et le nom sont abrégés ; la signature porte toujours sur la forme complète | Dictionnaire de noms, préfixes (D-081 à D-086) | tranche 2 |

Définitions exactes : `GLOSSARY.md`. Pourquoi chaque choix : `docs/DECISIONS.md` (D-NNN).

## 4. Le chemin d'une donnée

```
 ÉCRITURE                                          RÉCEPTION
 l'hôte écrit                                      paquet reçu
   │                                                 │
   ▼                                                 ▼
 nom + HLC + parents                               décodage strict (forme canonique seule)
   │                                                 │
   ▼                                                 ▼
 empreinte (OpId) + signature                      refus de `order` et de la cellule `_mx`
   │                                                 │
   ▼                                                 ▼
 journal + fusion CRDT                             signature vérifiée
   │                                                 │
   ▼                                                 ▼
 garde, file par priorité                          registre : clé autorisée à cet HLC ?
   │                                                 │
   ▼                                                 ▼
 envoi quand un lien a de la place                 HLC pas trop en avance ? parents connus ?
                                                     │
                                                     ▼
                                                   journal + fusion, puis l'hôte est prévenu
```

Détail : `docs/ARCHITECTURE.md` §5.

## 5. L'architecture : un cœur sans fils

```
        ┌──────────── matrix (façade : configuration, assemblage) ────────────┐
        │                                                                     │
 hôte ─►│ Adapter ─► ┌───────────── CŒUR PUR (aucune entrée-sortie) ───────┐ │
(HYDRIS)│            │ mx-engine (machine à états)                         │ │
        │            │ mx-core · mx-crypto · mx-registry                   │ │
        │            │ mx-dag · mx-crdt · mx-sched · mx-custody · mx-sync  │ │
        │            └──────────▲──────────────────────────▲───────────────┘ │
        │                       │ ports (traits, mx-ports)  │                 │
        │            Store : mémoire | redb      Transport : simulé | Zenoh   │
        └─────────────────────────────────────────────────────────────────────┘
```

Le cœur ne lit **ni le réseau, ni le disque, ni l'horloge** : il reçoit des événements et
rend des actions. C'est l'**architecture hexagonale** (ports et adaptateurs, D-002).

Pourquoi : on peut alors faire tourner des dizaines de nœuds dans un **simulateur
déterministe** (`mx-sim`) où une graine rejoue exactement le même scénario de coupures. Un
bug trouvé une fois se reproduit à volonté. Un outil maison (`cargo run -p xtask --
check-deps`) interdit au cœur de dépendre de Zenoh, d'un runtime asynchrone ou d'un stockage.

## 6. Où en est le projet

| Tranche | Contenu | État |
|---|---|---|
| 1 | Modèle, codec, crypto, registre | faite ; mesure dans `docs/RESULTATS.md` (verdict : trop gros) |
| 2 | Leviers de surcoût, `docs/FORMAT.md`, **gel du format v1** | en cours (PRD #75) |
| 3 à 6 | Journal, CRDT, priorités et garde, réconciliation et simulateur | à venir |
| 11, 7, 8 | Supervision des liens, stockage disque, transport Zenoh | à venir |
| 9, 13, 14, 15 | Façade et HYDRIS, banc réseau réel, mesure HYDRIS, finition | à venir |

Ordre d'exécution et mesures de chaque tranche : `docs/PLAN.md` §1. Les crates des tranches
futures existent déjà comme squelettes vides.

**Les quatre chiffres qui jugeront le projet** (D-060) : octets par opération ; octets de
rattrapage contre une méthode naïve ; délai d'un `Flash` sous charge ; reconvergence d'HYDRIS
seul contre HYDRIS avec mx.

**Limites connues** et pistes : `docs/LIMITES.md` (taille, absence de chiffrement, clé
capturée, horloges, croissance des CRDT, post-quantique…).

## 7. Comment le projet est fabriqué

- **Par tranches verticales**, chacune testée de bout en bout et terminée par une mesure.
- **Avec des agents IA**, selon la méthode de Matt Pocock (`CLAUDE.md`) : cadrage avec le
  porteur (`/grill-with-docs`), spécification en issue parente, tickets en sous-issues ; un
  agent `dev-tdd` par ticket, en TDD ; relecture sur deux axes (standards, conformité au
  ticket). **Seul le porteur fusionne.**
- **Code défensif** (`docs/agents/rust.md`) : aucune panique possible dans le cœur, erreurs
  typées, une valeur invalide ne peut pas exister (« parse, don't validate »).
- **Vérifié de plusieurs façons** : tests de propriétés (`proptest`), vecteurs de référence
  figés octet par octet, fuzzing (`fuzz/`), tests de mutation (`cargo mutants`), CI Linux et
  Windows (`scripts/ci.sh`).

## 8. Par où commencer

1. Ce fichier, puis `README.md` pour lancer la CI locale, puis le cours
   [`docs/cours/`](docs/cours/README.md) : un chapitre par technologie, avec la carte des
   crates.
2. `GLOSSARY.md` : le vocabulaire, à garder ouvert.
3. `docs/ARCHITECTURE.md` §1 à §5 : le modèle et les flux.
4. Le code de `mx-core` puis `mx-crypto`, avec leurs tests (`crates/*/tests`) : les tests
   montrent l'usage mieux que la doc.
5. `crates/mx-crypto/examples/surcout/` : l'outil qui mesure la taille réelle des enveloppes
   (`cargo run -p mx-crypto --example surcout`).
6. `docs/PLAN.md` et l'issue parente de la tranche en cours, avant de prendre un ticket.
7. `docs/DECISIONS.md` au besoin : chercher le D-NNN cité dans le code ou une issue.

## Tenue de ce fichier

Ce fichier vulgarise ; il ne décide rien. Il est mis à jour à chaque fin de tranche (état
d'avancement, idées clés nouvelles) et quand une décision change une notion présentée ici.

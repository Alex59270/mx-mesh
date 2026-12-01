# 1. Un cœur sans fils : l'architecture hexagonale

## L'idée

Un nœud mx fait trois sortes de choses : **décider** (accepter une opération, choisir quoi
envoyer), **parler au monde** (réseau, disque, horloge) et **servir un hôte** (HYDRIS).
L'architecture hexagonale sépare la première des deux autres :

- le **cœur** décide, sans jamais toucher au réseau, au disque ni à l'horloge ;
- il dialogue avec l'extérieur par des **ports** : des interfaces (des *traits* en Rust) ;
- des **adaptateurs** implémentent ces ports pour un monde précis : Zenoh ou un réseau
  simulé, redb ou la mémoire.

```
                 ┌──────────── adaptateurs ────────────┐
   hôte ─► Adapter                                      Transport ◄─► réseau (Zenoh | simulé)
                 │   ┌──────── cœur ────────┐           │
                 └──►│ événements ─► actions │◄──────────┘
                     └──────────┬───────────┘
                              Store ◄─► stockage (redb | mémoire)
```

Le cœur est une **machine à états** : il reçoit un événement (« trame reçue », « il est
telle heure ») et rend des actions (« envoie ceci », « stocke cela »). Même l'heure lui est
**donnée** : il ne la lit jamais.

## Pourquoi c'est central pour mx

1. **Simulation déterministe.** Puisque le cœur ne lit ni horloge ni réseau, on peut faire
   tourner 50 nœuds dans un seul programme, avec un temps virtuel et des coupures tirées
   d'une graine. Même graine, même déroulé, octet pour octet : un bug se rejoue à volonté
   (`mx-sim`, tranche 6).
2. **Indépendance de l'hôte.** Le cœur n'impose ni runtime asynchrone ni transport : un
   intégrateur branche le sien.
3. **Tests simples.** On teste le cœur avec des doubles de ports, sans réseau.

## Dans le code

- Les ports : `crates/mx-ports/src/lib.rs` — `Signer`, `Store`, `Scheduler`,
  `CustodyPolicy`, `Reconciler`, `Transport`, `Adapter`, et `OrderHandler`, volontairement
  vide (la classe `order` est rejetée).
- Le contrat des ports est figé par des tests : `crates/mx-ports/tests/`.
- Seule implémentation réelle aujourd'hui : `Signer`, par `Ed25519Signer`
  (`crates/mx-crypto/src/signer.rs`). Les autres arrivent avec leurs tranches.
- **La règle est vérifiée, pas seulement écrite** :
  - `cargo run -p xtask -- check-deps` refuse qu'un crate du cœur dépende de Zenoh, d'un
    runtime asynchrone, d'un stockage ou d'une source d'aléa (`xtask/src/`) ;
  - `crates/mx-core/tests/no_clock.rs` vérifie que `mx-core` ne lit jamais l'horloge.

## Pour aller plus loin

- `docs/ARCHITECTURE.md` §4 : les couches et la règle de dépendance.
- D-002 (cœur synchrone sans entrées-sorties), D-017 et D-035 (règle de dépendance).
- Alistair Cockburn, *Hexagonal architecture* (2005), l'article d'origine.

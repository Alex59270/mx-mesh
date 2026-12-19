# Reprise post-T4 : vérifications (2026-12-19)

> Note de recherche datée. Elle ne décide rien : toute décision reste une `D-NNN` de
> l'utilisateur. Vérifications faites sur `main` @9e61714 et sur le tracker GitHub le
> 2026-12-19. Brouillon, non diffusé.

## 1. Tableau de vérification

| Point | Verdict | Preuve |
|---|---|---|
| Tickets T4 tous fermés | confirmé | 13 sous-issues de #229 fermées (#211, #231 à #241, #271) ; seul #229 reste ouvert au jalon `Tranche 4` |
| `cargo mutants` : 896 mutants, 0 survivant, 2 délais | confirmé | commentaire de fin de tranche sur #229 (2026-12-18, `main` @180157f) ; absent de `RESULTATS.md` (aucune règle ne l'y exige) |
| D-157 existe, texte conforme | confirmé | `docs/DECISIONS.md:3515` |
| D-158 existe, texte conforme | confirmé | `docs/DECISIONS.md:3542` |
| D-159 : `k` hors auteur, préfixes 16 o à confirmer en T5 | confirmé | `docs/DECISIONS.md:3568` |
| D-160 = « cache LRU borné + profil classe 0 + compilation `no_std` » | **faux** | `docs/DECISIONS.md:3597` : D-160 dit « le cache de classe 0 reste à 8 ; l'étalement du recalcul (#275) passe en T5 et devient obligatoire avant toute revendication classe 0 ». Le cache LRU et la compilation croisée relèvent de D-142 et #239/#241 |
| Contradiction entre D-157 et D-160 | aucune trouvée | réciprocités D-142 ↔ D-160 et D-138 ↔ D-160 présentes (`:3140`, `:3060`) |
| L-16 présente | confirmé | `docs/LIMITES.md:482` ; la purge est en T7a |
| L-5 présente | confirmé | `docs/LIMITES.md:299` (mesurée en T4, règle en T7a) |
| R-10, R-14 | confirmé, mais dans `PLAN.md` | `docs/PLAN.md:184` et `:188` ; `LIMITES.md` renvoie à R-10 (`:35`), pas à R-14 |
| 11 o (delta) contre 154 o publiés | confirmé | `docs/RESULTATS.md:1467`, `:1487` (« 136 à 154 o ») |
| 69 o par élément vivant | confirmé | `docs/RESULTATS.md:1656` |
| Journal 176-211 o/op | confirmé | `docs/RESULTATS.md:1459` |
| 20 Ko retenus, ~8 500 trames/s | confirmé | `docs/RESULTATS.md:1252`, `:1256` (8 500 à 8 850) |
| 126 ms pour 1 000 entités, 2,2 Ko/entité | confirmé | `docs/RESULTATS.md:1246`, `:1249` |
| #241 « ouvert » | **faux** | #241 est **fermée** : elle portait la mesure sur hôte et la compilation croisée, livrées. **Aucune issue ouverte** ne suit la mesure sur MCU réel qu'exige D-158 |
| #275 en T5 | confirmé | jalon `Tranche 5`, mais toujours `needs-triage` |
| #273, #274 | fermées | closes par D-157 et D-158 |
| #279, #280 | ouvertes, jalon `Outillage` | #279 déjà `ready-for-agent` ; #280 `needs-triage` |
| Test « 0 % de faux rejets sur `state` » (D-137) | **partiel** | D-137 ne fixe aucun critère chiffré « 0 % ». Couverture existante : `mx-engine/tests/engine/clock.rs:94` (`state` admis avec des jours d'avance), `:166` (pas de fenêtre sur `state`) ; `mx-sim/tests/crdt_partition.rs:395-406` (convergence sur 30 graines, dérive jusqu'à 1 h). Il n'existe ni scénario de dérive multi-jours ni taux mesuré : il faut l'horloge par nœud de `mx-sim`, renvoyée en T6 (D-140, D-151) |
| `mx-crdt` plus « squelette » | confirmé dans le code, **doc en retard** | `ARCHITECTURE.md` §4.1 dit encore « tranche 4 (en cours) », « ensembles et maps à suivre », « recalcul à suivre » |
| `mx-sched`, `mx-custody` squelettes | confirmé | 19 et 18 lignes dans `lib.rs` |
| 18 crates existants + 5 prévus | confirmé | `ls crates` = 18 ; prévus : `mx-metrics`, `mx-transport-udp`, `mx-crypto-link`, `mx-adapter-cot`, `mx-link` |
| Paragraphe HLC sous partition (§3.2) | confirmé, conforme à D-137 | `docs/ARCHITECTURE.md:96-102` |
| `INTEGRATION.md` porte D-157 et D-158 | confirmé | `docs/INTEGRATION.md:325` (§9) et `:123` (§4) |
| Ligne T5 de `PLAN.md` à jour | **non** | `docs/PLAN.md:35` ne cite ni #275 (D-160), ni la confirmation du format d'accusé (D-159), ni `_mx` d'abord au `LinkUp` et `NameHint` reportés en T5 par D-142 |
| Page « Why mx » (D-146) | **absente** | aucune page dans le dépôt ; D-146 la rattache à la vulgarisation de fin de tranche |
| P19 : entretiens tracés | 0 dans le dépôt | aucune trace d'entretien ; `todo-avant-tranche-4.md` 4.1 (session Business Model) non cochée. Hors dépôt : non vérifiable |
| Skills `setup-matt-pocock-skills`, `/wayfinder`, `/grill-me`, `/implement`, `/implement-spec` | **indisponibles** | absentes de cette session. La configuration est déjà faite (`docs/agents/`). Équivalents : `grilling`, `grill-with-docs`, et `dev-tdd` (CLAUDE.md) pour l'implémentation |

## 2. Écarts entre la mission et le dépôt

1. **Critères de preuve P19.** D-143 et la note N1 (Q4) fixent : incident ou trace de perte
   documenté ; contraintes chiffrées ; **gestion des clés** ; **critère d'acceptation chiffré** ;
   **engagement concret**. La mission cite à la place « contournement cassé, volonté de
   payer/intégrer, refus de dépendance ». Le kit P19 suivra D-143, sauf arbitrage contraire.
2. **Candidats P19 et D-124.** N1 §4 (point 5) classe Green Communications parmi les acteurs
   d'orientation défense : la citer en veille est compatible avec D-124, en faire un partenaire ou
   un marché rouvrirait D-124. SandFox n'apparaît nulle part dans le dépôt (non vérifiable).
   D-143 vise des opérateurs « secours, maritime, robotique ».
3. **Mesure MCU.** La mission présente #241 comme le suivi de la mesure sur carte ; or #241 est
   close et aucune issue ne porte la mesure MCU (D-158, critère d'arrêt d'intégration).
4. **D-160** : son texte réel est rapporté au §1.
5. **Ordre « Flash > Immediate > Routine » et « héritage causal »** : présents dans D-013 et
   `ARCHITECTURE.md` §3.4 ; le cadrage T5 les reprend tels quels.

## 3. Ce que je n'ai pas vérifié

- Les chiffres de `RESULTATS.md` n'ont pas été rejoués (lecture seule).
- L'état des contacts P19 hors dépôt (courriels, appels) : non vérifiable.
- La CI de `main` @9e61714 : non consultée.

## 4. Décisions de fin T4 (2026-12-19, avec l'utilisateur)

- **#229** : fermée, avec un commentaire qui renvoie à `RESULTATS.md`, #275 et la mesure MCU.
- **#283** (nouvelle) : mesure sur microcontrôleur réel, jalon `Tranche 5`, protocole minimal
  dans l'issue. Matériel : nRF52840-DK (Cortex-M4F, 256 Ko de RAM, J-Link intégré), ESP32-C3 en
  option ; l'utilisateur achète la carte et mesure.
- **Triage** : #279 inchangée (`ready-for-agent`, Outillage) ; #280 passée `ready-for-agent`
  avec un brief (variante `xtask restamp`, contrôle CI inchangé) ; #275 et #283 `enhancement`,
  `needs-triage` jusqu'au PRD T5.

## 5. Revue d'architecture courte

- `ARCHITECTURE.md` : §3.3 (`state` décrit les types livrés), §4.1 (`mx-crdt` livré, `mx-engine`
  décrit cache, recalcul, filtre de relais, `Retract`), renvois `AccessPolicy` vers T5b.
- `INTEGRATION.md` portait déjà D-157 et D-158 ; seuls les renvois T5 → T5b changent.
- `PLAN.md` : lignes 5 et 5b, ordre d'exécution, R-8.
- Non fait : page « Why mx » (D-146), absente ; à écrire avec la vulgarisation, après accord.

## 6. P19

Kit prêt dans `docs/recherche/p19-kit-2026-12-19/` : courrier type, questionnaires technique et
marché (critères de D-143), grille de verdict, suivi. Cibles civiles seulement. Rien n'est
envoyé : l'envoi revient à l'utilisateur.

## 7. Cadrage T5

D-161 à D-164 (acceptées le 2026-12-19) : découpage T5 / T5b et mesures de clôture ; étalement du
recalcul ; `mx-sched` ; accusé de garde et sécurisation. Après une revue complémentaire de
l'utilisateur (2026-12-20) : D-162 amende D-138 (valeur périmée bornée à `ceil(N / budget)`
`Tick`, mesurée), défauts 8 en classe 0 et sans limite ailleurs ; bascule de voisin limitée au
lien direct (D-163) ; réémission sans limite d'essais, suspendue sans lien, refus d'un `k`
inatteignable (D-164) ; mode feuille comme réglage (D-165) ; porte de trois entretiens P19 comptés avant le
cadrage de la tranche 6 (D-166). Le PRD (`/to-spec`) et les tickets
(`/to-tickets`, #275 en tête) suivent, après l'accord sur la PR documentaire.

## 8. En attente d'un arbitrage de l'utilisateur

- Pousser la branche `docs/alignement-post-t4` et ouvrir sa PR (relecture `code-review`, puis
  fusion par l'utilisateur).
- Publier le PRD T5 et ses tickets ; créer le jalon `Tranche 5b` au cadrage de T5b.
- Envoyer les courriers P19.
- Écrire la page « Why mx » (D-146).

## 9. Non fait, et pourquoi

- Skills `/wayfinder`, `/grill-me`, `/implement`, `/implement-spec` : indisponibles ;
  remplacées par `grill-with-docs` et `grilling`, puis par `dev-tdd` pour l'implémentation.
- Implémentation T5 : attend le PRD et les tickets publiés.
- Aucun contact externe, aucun push, aucune PR.

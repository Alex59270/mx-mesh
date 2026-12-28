---
name: red-team-slice
description: Revue contradictoire (mode court par défaut pour une question, mode complet pour une tranche) multi-modèles d'une tranche, d'un sous-système ou d'un pré-cadrage : avocat du diable, vérification ligne par ligne dans le code par sous-agents, veille sur sources primaires, débat en 2 tours avec un autre modèle, et sondes empiriques / mini-benchmark jetable.
---

# Red-team d'une tranche ou d'un sous-système (`red-team-slice`)

Complète `/grill-with-docs` (cadrage amont), `code-review` (relecture de diff) et `/retro` (processus).
À utiliser :
- après une tranche livrée, pour challenger ses décisions `D-NNN` et limites `L-NN` avant la suite ;
- avant le pré-cadrage d'une tranche risquée (`T7a` stockage/purge, `T8` transport/AEAD, gel `format-v1.0`) ;
- pour auditer l'interaction entre deux briques développées séparément (ex. `mx-custody × mx-sync`).

## Choisir le mode (D-237)

- **Court, par défaut** : une question, une décision ou un défaut.
- **Complet** : une tranche entière, l'interaction de plusieurs briques, ou un gel de format.

## Mode court

1. **Question** : une phrase, et le résultat qui ferait changer d'avis, écrits avant tout essai.
2. **Lecture** : les décisions, limites et lignes de code concernées, sans sous-agent. Deux ou trois
   critiques au plus, chacune avec `fichier:ligne`.
3. **Essai** : un banc jetable pour la critique la plus grave, avec un témoin (voir les règles).
4. **Second avis** : un échange en deux tours avec un autre modèle (étape 4 du mode complet).
5. **Rapport** : 150 lignes au plus, verdict en premier.

La veille externe et les sous-agents ne servent que si la question ne peut pas être tranchée sans eux.

## Règles impératives

- **Lecture seule** dans l'arbre principal (`git status` reste propre ; `main` jamais modifié).
- **Aucune affirmation gratuite** : chaque soupçon est vérifié dans le code (`fichier:ligne`) et chaque référence externe est vérifiée sur la source primaire (code GitHub, RFC, article).
- **Témoin obligatoire** : tout banc est d'abord lancé sur un cas au résultat connu et sur la version actuelle. Si le témoin ne donne pas le résultat attendu, aucun chiffre du banc n'est cité.
- **Conclusion obligatoire** : « à traiter avant le MVP : oui ou non », avec la raison en une phrase.
- **Rapport privé** : écrit dans le dossier que donne l'orchestrateur, hors du dépôt. Ni branche, ni commit, ni poussée.
- **L'utilisateur tranche seul** : ce skill ne modifie pas `docs/DECISIONS.md` et ne lance aucune PR sans son accord explicite.
- **Périmètre borné en mode multi-goulots** : si l'audit couvre 3 à 5 goulots d'un coup, lancer au plus 1 sous-agent de lecture par goulot et regrouper le débat contradictoire en **un seul** échange en 2 tours consolidé.
- **Nettoyage en fin de run** : fermer tous les sous-agents / tâches de fond, supprimer les worktrees jetables (`exp/bench-*`).

## Mode complet : protocole en 5 étapes

### 1. Avocat du diable initial & fraîcheur des chiffres (orchestrateur)
Lire en parallèle :
- les décisions `D-NNN` concernées dans `docs/DECISIONS.md` ;
- les limites `L-NN` dans `docs/LIMITES.md` ;
- les chiffres publiés dans `docs/RESULTATS.md` (**vérifier le commit mesuré vs `HEAD`** pour détecter les chiffres périmés ou régressions silencieuses) ;
- les contraintes terrain et attentes du projet (`docs/ARCHITECTURE.md` §1–2, `docs/PLAN.md`, entretiens P19, fiches hors du dépôt ; kit `docs/recherche/p19-kit-*/`).

Formuler **4 à 6 critiques franches** confrontant les décisions prises, les chiffres réels et les besoins terrain (inclure les décisions anciennes qui ne sont pas des sciences infuses).

### 2. Vérification factuelle dans le code (sous-agents en parallèle)
Lancer 2 à 5 sous-agents en lecture seule, un par crate ou goulot, avec la règle modèle suivante (banc A/B 2026-12-26) :
- **`inherit` par défaut** pour les audits complets de cette étape (rappel complet, moindre volume d'appels et de tokens, cohérent avec `AGENTS.md` / `CLAUDE.md`) ;
- **`flash`** réservé aux tâches ciblées ou au contrôle intermédiaire de l'étape 4 (rappel complet, mais plus coûteux en appels/tokens sur un audit complet) ;
- **`flash_lite` explicitement interdit** pour les audits de code de l'étape 2 (échec au banc A/B : ~1/8 de rappel, fausses affirmations, bugs manqués).

Chaque sous-agent vérifie :
- formules exactes, constantes, volume de code (LOC) et complexité réelle ;
- fraîcheur et écarts entre la documentation (`RESULTATS.md`, `FORMAT.md`, `LIMITES.md`) et le code courant (`HEAD`) ;
- interactions fragiles entre décisions empilées ;
- ce que les tests et scénarios `mx-sim` exercent réellement (et ce qu'ils masquent).

Chaque retour doit citer les références exactes `fichier:ligne`.

### 3. Veille externe sur sources primaires (optionnelle mais recommandée)
Comparer les choix du dépôt à l'état de l'art (dépôts GitHub, crates Rust, RFC, articles récents).
Toujours **vérifier les sources primaires** (ex. `no_std` réel, modèle de transport, hypothèse d'ordre ou de perte) plutôt que des résumés secondaires.

### 4. Débat contradictoire multi-modèles (2 tours)
Confronter le diagnostic étayé à un **second modèle indépendant en lecture seule** :
- depuis Gemini/Antigravity : `claude -p --output-format json --permission-mode plan` puis `--resume <session_id>` (via redirection de fichier ou heredoc `<<'EOF'` pour éviter l'interprétation des backticks) ;
- depuis Claude Code : `agy -p "$(cat question.md)" --mode plan --output-format json`, puis la même commande avec `--resume <identifiant de conversation>` pour le tour 2. Si `agy` ne répond pas, un sous-agent Claude d'un autre modèle, et le rapport le dit.

- **Tour 1** : présenter la thèse d'avocat du diable + les preuves code ; demander au contradicteur :
  1. Où le diagnostic est **vrai et grave** ;
  2. Où il est **excessif, biaisé ou inexact** ;
  3. Ce qui a été **manqué** dans le code ou les décisions ;
  4. Ses 4–5 propositions concrètes avec risques.
- **Contrôle intermédiaire** : vérifier dans le code (via un sous-agent en lecture seule ciblé, `flash` ou `inherit`) les angles morts remontés par le contradicteur avant le Tour 2.
- **Tour 2** : intégrer les corrections + la veille externe + les mesures rapides, remettre en cause les décisions/limites anciennes si justifié, et converger vers un ordre de bataille en laissant explicites les **désaccords résiduels**.

### 5. Sondes empiriques rapides, mini-benchmark jetable et rapport final
- **Sondes empiriques rapides en worktree isolé** (`exp/bench-*`, **aucun `git push`**, lancées en parallèle du Tour 1/2 quand l'environnement Linux dispose des outils et que ça tient en < 3 min) :
  - micro-banc existant (`perf_acl`, etc.) si un chiffre de `RESULTATS.md` semble périmé ;
  - build ELF `thumbv7em-none-eabihf` + rejeu Renode natif + top symboles (`readelf -sW`) si la classe 0 est dans le périmètre ;
  - test de fumée `cargo +nightly fuzz` (15–30 s/cible, `-rss_limit_mb=512`) sur les décodeurs touchés (sans le présenter comme une preuve d'absence de DoS) ;
  - mini-benchmark comparatif (`--release`, 3 graines, < 3 min) si un levier mérite d'être chiffré avant arbitrage.
- **Rapport de synthèse** (règle « Rapport privé »), verdict en premier, structuré en 5 sections :
  1. **Conclusions prouvées** (mesures + code, et excès corrigés pendant le débat) ;
  2. **État de l'art vérifié** (ce qui est réutilisable vs les mythes démontés) ;
  3. **Décisions `D-NNN` et limites `L-NN`** : à rouvrir maintenant / à préparer / à garder intactes ;
  4. **Tableau des pistes d'amélioration** : *Véracité* (`Prouvé dans le code` / `Prouvé par mesure` / `Hypothèse`), *Risque si on le fait*, *Risque si on ne le fait pas* ;
  5. **Nuances/désaccords résiduels** et **questions d'arbitrage pour l'utilisateur**.

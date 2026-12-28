# Relecture

Règles de tout relecteur, avec ou sans fiche `relecteur-*`, delta compris (D-233). L'orchestrateur
donne ce fichier à lire dans chaque prompt de relecture.

## Pour l'orchestrateur

- **Modèle** : distinct de l'auteur et au moins aussi fort que lui. Auteur Sonnet : Opus, celui des
  fiches. Auteur Opus : un autre modèle de force au moins égale ; s'il n'y en a pas, demande à
  l'utilisateur. C'est le seul cas, avec un relecteur sans fiche, où le modèle se choisit au
  lancement.
- **Prompt** : l'arbre relu, le SHA, le point fixe, les tickets et ce fichier. Ni avis, ni résultat
  à croire. Pour un delta, ajoute les remarques à lever.
- **Essai ciblé** : demande-le quand le sujet est important : chaîne sensible (format, crypto,
  D-NNN, règles) qui change du code, réseau, stockage ou reprise après panne. Avec deux relecteurs,
  un seul suffit. Ailleurs, il est facultatif.
- **Suivi** : ajoute au verdict posté la ligne « relecture : <modèle>, tour N, N essais ; bloquants
  et importants : N par lecture, N par essai ; N fausses alertes ». Un verdict sans défaut la porte
  aussi. Le bilan se lit dans ces lignes au `/retro` qui suit la dixième PR, avec le coût des
  relecteurs relevé dans les journaux des sessions.

## Pour le relecteur

- **Juge par toi-même.** Un « déjà vérifié » n'est pas une preuve. Si tu connais un verdict
  antérieur, arrête tes remarques avant de le lire ; un delta part des remarques à lever.
- **Essai ciblé** : exécute le comportement le plus risqué du diff, là où les tests de la PR ne vont
  pas : durée, redémarrage, entrée fautive, voisin hostile. Donne la commande et le résultat, même
  sans défaut trouvé.
- **Copie jetable** : l'essai se fait dans un dossier neuf (`mktemp -d`), hors de l'arbre relu,
  rempli par `git -C <arbre relu> archive <sha> | tar -x -C <dossier>`. Rien n'y est commité ni poussé.
  Elle a son propre `CARGO_TARGET_DIR`, neuf, jamais celui d'un autre arbre : Cargo peut reprendre un
  `xtask` qui contrôle l'arbre compilé en premier, et rendre un faux « OK ».
  Supprime ce dossier à la fin, ou donne son chemin s'il sert de preuve.
- **Preuve** : tout bloquant ou important porte l'une de ces preuves :
  - un essai ou une commande, avec son résultat ;
  - pour du code, le chemin exact et l'entrée ou l'état qui échoue ;
  - pour un texte, un test ou un critère manquant, la règle ou le critère cité, avec le fichier et
    la ligne en cause.

  Sans preuve, écris « à vérifier » et classe la remarque mineure.
- Marque chaque remarque « lecture » ou « essai ».

# Recherche T3 : p2panda et Willow (L-9)

Objet : nourrir le cadrage de la tranche 3 (journal causal signé de mx-mesh, au plus 3 parents, trames de 200 o).
Date de la recherche : 2026-12-08. Sources primaires seulement. Ce qui n'a pas pu être lu est signalé « non vérifié ».

## Résumé

- p2panda et Willow n'ont pas le même modèle que mx-mesh. p2panda : un journal linéaire par auteur (`seq_num` + `backlink`), plus un champ `previous` pour la causalité entre journaux. Willow : aucun lien causal, un état par (sous-espace, chemin) où le plus récent gagne.
- Dépendance manquante : aucune attente bornée dans les deux. p2panda met l'opération en attente et la ré-essaie ; le tampon hors ordre est borné par un paramètre dans l'ingestion, non borné dans l'ordonnanceur partiel (docs 0.3.1). Willow n'a pas le cas.
- Équivocation : ni détectée comme faute, ni sanctionnée, ni prouvée de façon transmissible dans les specs lues. p2panda traite les forks comme un sujet ouvert (tolérance aux forks).
- Bombe de branches : aucun quota ni élagage de têtes trouvé. Seul l'élagage de préfixe (`PruneFlag` chez p2panda, `prefix pruning` chez Willow) borne le stockage.

## 1. Opération reçue dont les dépendances manquent

### p2panda-core / p2panda-stream

Un en-tête p2panda porte `seq_num`, `backlink` (hash de l'opération précédente du même auteur) et `previous` (dépendances causales). Les journaux sont à auteur unique ; la validation du lien arrière vérifie même clé publique, `seq_num` exactement +1, hash du backlink égal.
Source : https://docs.rs/p2panda-core/latest/p2panda_core/operation/fn.validate_backlink.html

Ingestion (`ingest_operation`, p2panda-stream 0.5.1) :
- Si `seq_num` n'est pas le suivant : renvoie `Retry` avec le nombre d'opérations manquantes. C'est un signal à l'appelant, pas une boucle interne.
- `MaxAttemptsReached` existe dans l'énumération d'erreurs, mais `ingest_operation` ne le renvoie jamais : la limite d'essais est à la charge de l'appelant.
- Si le `seq_num` est en dessous de l'attendu (opération déjà élaguée) : `Outdated`, transmise sans être stockée.
- Un commentaire du code reconnaît un comportement indéfini pour les forks dans un journal élagué.
Source : https://docs.rs/p2panda-stream/0.5.1/src/p2panda_stream/operation.rs.html

Tampon hors ordre (`IngestExt::ingest`, 0.2.0) : « The buffer size determines the maximum number of out-of-order operations in a row this method can handle. » Un tampon de 100 absorbe un journal entier de 100 opérations à l'envers.
Source : https://docs.rs/p2panda-stream/0.2.0/p2panda_stream/trait.IngestExt.html

Ordre partiel (`PartialOrder`, 0.3.1) : chaque élément est `ready` (toutes ses dépendances traitées) ou `pending`. Un élément pending reste en file ; à l'arrivée d'une dépendance, les dépendants sont revérifiés récursivement. Pas de contrôle de cycle. Aucune borne de taille de la file n'est documentée (non vérifié dans le code ; le module `ordering` de la 0.5.1 n'a pas pu être lu).
Source : https://docs.rs/p2panda-stream/0.3.1/p2panda_stream/partial/struct.PartialOrder.html

Demande ciblée : la couche stream n'en fait pas. La récupération relève de la synchronisation (`p2panda-sync`, journaux en ajout seul, par hauteurs de journal). L'article de 2025 sur les flux se limite à poser la question « l'opération est-elle arrivée dans le désordre et faut-il attendre ? » et à rejouer les opérations non traitées après un redémarrage.
Sources : https://github.com/p2panda/p2panda ; https://p2panda.org/2025/07/09/streams-transactions-crash-resilience.html

### p2panda-auth

Groupes stockés en DAG. Le champ `previous` donne l'ordre causal. Les pairs convergent « même quand les opérations sont reçues dans le désordre ». La doc lue ne dit pas comment l'attente est faite.
Source : https://docs.rs/p2panda-auth/latest/p2panda_auth/

### Willow

Sans objet : une entrée Willow ne dépend d'aucune autre. Elle est comparée aux autres par ses seuls champs. Les manques sont comblés par la synchronisation, pas par une attente de parents :
- RBSR : les pairs comparent des empreintes de régions, découpent en cas de différence, et envoient les éléments d'une petite région directement. Source : https://willowprotocol.org/specs/rbsr/index.html
- Contrôle de flux LCMUX : le serveur accorde des « guarantees » de tampon par canal, le client ne peut pas dépasser, les messages optimistes sans place sont jetés. Source : https://willowprotocol.org/specs/lcmux/index.html
- Les requêtes sont explicites (`RequestEntries`, `RequestPayloadSlice`) et annulables ; un message invalide fait abandonner la session. Source : https://willowprotocol.org/specs/wtp/index.html

## 2. Équivocation et branches concurrentes d'un même auteur

p2panda :
- Le validateur de lien arrière refuse deux opérations de même `seq_num` en pratique côté ingestion (`BacklinkMismatch`, `SeqNumNonIncremental`) : la seconde est rejetée, pas conservée comme preuve.
- Un ticket « Log integrity validation » (fermé, 2024) listait « detect forks » ; la page ne dit pas comment. Source : https://github.com/p2panda/p2panda/issues/552
- Le ticket #642 (fermé janv. 2026) définit la « fork tolerance » : l'auteur peut continuer à écrire après un fork. Il compare des structures (journal simple, arbre en ajout seul, avec élagage). Un journal simple n'est pas cohérent à terme sous forks ; un arbre appliquant toutes les opérations l'est. Aucune détection ni sanction décrite. Source : https://github.com/p2panda/p2panda/issues/642
- Le ticket #919 (ouvert, janv. 2026) : « Make log sync protocol implementation fork tolerant », sans description. Donc la synchronisation actuelle ne tolère pas bien les forks. Source : https://github.com/p2panda/p2panda/issues/919
- Détecté ? partiellement (rejet à l'ingestion). Sanctionné ? non trouvé. Preuve transmissible ? non trouvée.

Willow :
- Deux entrées du même auteur au même chemin ne sont pas une faute : la plus récente gagne, à égalité le plus grand `payload_digest`, puis la plus grande `payload_length`. Pas de notion d'équivocation dans la spec. Les horodatages sont des valeurs « revendiquées ». Source : https://willowprotocol.org/specs/data-model/index.html
- Détecté ? non. Sanctionné ? non. Preuve ? non (deux entrées signées existent, mais rien ne les traite comme preuve).

Pour mémoire, hors des deux projets : la littérature (2P-BFT-Log, Lavoie) définit la preuve de fork comme deux entrées signées du même auteur avec le même prédécesseur, transmissible et irréfutable. C'est l'idée la plus proche du besoin de mx-mesh. Source : https://arxiv.org/abs/2307.08381

## 3. Limite du nombre de branches ou de têtes

- p2panda : pas de quota de têtes trouvé. Le seul élagage est le `PruneFlag` (en-tête qui autorise la suppression de tout ce qui précède). Le tampon hors ordre est borné par un paramètre de l'appelant à l'ingestion. Sources : https://docs.rs/p2panda-core/latest/p2panda_core/ ; https://docs.rs/p2panda-stream/0.2.0/p2panda_stream/trait.IngestExt.html
- Willow : l'état est borné par construction (un enregistrement par chemin et sous-espace) et par l'élagage de préfixe ; les paramètres `max_component_length`, `max_component_count`, `max_path_length` limitent la taille des chemins. Pas de branches. Source : https://willowprotocol.org/specs/data-model/index.html
- Aucun des deux ne traite une « bombe de branches » d'un auteur malveillant. À définir dans mx-mesh.

## 4. Idées transférables et ce qui ne s'applique pas

Idées transférables :
1. Séparer la validation en trois issues explicites, comme `ingest_operation` : complet, `Retry` avec le nombre de manquants, `Outdated`. Le cœur de mx-mesh peut renvoyer « parents manquants : liste de hachages » à l'appelant, qui décide d'attendre ou de demander. Le nombre de tentatives et la taille de la file d'attente doivent être des paramètres bornés, ce que p2panda laisse à l'appelant et ce que sa file `pending` ne borne pas. Sur des nœuds à 200 o par trame, une file bornée avec éviction est nécessaire.
2. Traiter l'équivocation comme une preuve : deux opérations signées du même auteur au même rang, conservées et transmissibles, plutôt que simplement rejetées comme chez p2panda. Cela s'appuie sur 2P-BFT-Log. Un quota de têtes par auteur peut s'y rattacher (au-delà, l'auteur est exclu).
3. Secondaire : la synchronisation à la Willow par empreintes de régions (RBSR) et crédits de tampon (LCMUX) montre comment borner la mémoire du receveur par des garanties explicites.

Ce qui ne s'applique pas :
- Meadowcap (capacités) : sujet de la tranche 5.
- Le modèle « le plus récent gagne » de Willow : mx-mesh est un journal causal, sans écrasement.
- L'horodatage Willow : valeur revendiquée, non fiable, et inutile à un ordre causal.
- p2panda : journaux linéaires par auteur avec un seul `backlink` ; mx-mesh admet jusqu'à 3 parents. Le `previous` de p2panda n'a pas de plafond connu (non vérifié).
- Le groupe DAG de p2panda-auth (résolveur de conflits de droits) : hors périmètre.

## Limites de cette recherche

- Le module `ordering` de p2panda-stream 0.5.1 et le code de `p2panda-sync` n'ont pas été lus : la borne de la file pending et la demande ciblée côté sync sont non vérifiées.
- Les pages de specs Willow `sync` / WGPS ne se sont pas ouvertes ; RBSR, LCMUX, WTP et le modèle de données ont été lus.
- Les noms de champs de l'en-tête p2panda (`backlink`, `previous`, `seq_num`) viennent des docs des fonctions de validation et du ticket #552, non de la page de la structure `Header` (introuvable).

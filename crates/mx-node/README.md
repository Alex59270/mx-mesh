# mx-node

Programme d'un nœud mx relié à un serveur TAK. Il lit un fichier de configuration, le juge avec
les clés et les droits qu'il désigne, et crée les fichiers d'un essai à deux nœuds.

**Ce qu'il ne fait pas encore.** Il ne lance aucun nœud : ni lien entre nœuds, ni boucle, ni
journal ouvert, ni connexion au serveur TAK. Une section `[link]` est refusée.

## Commandes

```text
mx-node create <dossier> <théâtre> <cellule>   crée un essai à deux nœuds
mx-node rights <fichier des droits>            affiche les droits en clair
mx-node check <configuration>                  juge la configuration, sans rien connecter
```

Code de retour : 0 si tout va bien, 1 pour un refus (dit sur la sortie d'erreur), 2 pour une
commande inconnue.

## Créer les clés d'un essai

Sous Linux ou un autre Unix (ailleurs, la commande refuse) :

```sh
mx-node create essai t1 c1
```

Théâtre et cellule : lettres minuscules, chiffres, `_` et `-`, 5 caractères au plus à eux deux.
Le dossier doit être vide ou absent : rien n'est écrasé. Si la commande échoue en écrivant,
supprimer le dossier et recommencer.

```text
essai/admin/anchor.key                          clé d'administration : à garder hors des nœuds
essai/a/{node.toml, identity.key, rights.toml}  à donner à la première machine
essai/b/{node.toml, identity.key, rights.toml}  à donner à la seconde
```

Copier `a` et `b` en gardant les droits d'accès (`scp -p`, `rsync -a`), sinon faire
`chmod 600 identity.key`. La clé d'administration signe les droits : qui la détient peut tout
ouvrir. Aucun nœud ne la lit ; la ranger ailleurs, hors ligne.

## Les fichiers

Les clés ne doivent être lisibles que par leur propriétaire (mode 0600 ou 0400) : sous Unix, une
clé que le groupe ou les autres peuvent lire ou modifier est refusée. Hors d'Unix, les droits
d'accès ne sont pas contrôlés. Une clé n'est jamais affichée.

| Fichier | Format |
|---|---|
| `identity.key` | 32 octets bruts : la graine Ed25519 du nœud |
| `anchor.key` | 32 octets bruts : la graine Ed25519 d'administration |
| `rights.toml` | ancre et opérations signées, ci-dessous |

### Droits

```toml
version = 1
theatre = "t1"
anchor = ["<64 chiffres hexadécimaux : clé publique d'administration>"]
operations = [
  "<hexadécimal d'une enveloppe canonique de forme 0 (docs/FORMAT.md)>",
]
```

`anchor` est la liste des clés publiques d'administration. Les droits sont portés par les
opérations : l'enrôlement de chaque clé de nœud, et son droit d'écrire sous un préfixe. Chaque
opération est signée par une clé d'`anchor` et admise au registre dans l'ordre du fichier ; son
contenu est celui de `docs/FORMAT.md` §9. L'hexadécimal est en minuscules.

Le fichier est refusé en entier, avec le rang de l'opération fautive, pour : une clé ou une table
inconnue, une `version` autre que 1, un théâtre ou une clé d'ancre inutilisables, une clé d'ancre
en double, aucune opération, une opération illisible, mal signée ou refusée par le registre, plus
de 1 Mio.

`check` ne juge que le nœud de la configuration : un fichier sans l'enrôlement ou le droit de
l'autre nœud est accepté, et les écritures de celui-ci sont alors refusées.

Ces droits ne vont pas dans le journal : ils ne sont **pas transmis aux voisins**. Les deux nœuds
reçoivent le même fichier.

## Configuration

```toml
journal = "journal.redb"
rights = "rights.toml"

[matrix.node]
identity = "identity.key"

[matrix.transport]
frame_bytes = 1200

[cot]
cell = "c1"

[tak]                                  # facultative
connection = "tak-a"
address = "tak.example:8089"
server_name = "tak.example"
authorities = "tak/ca.pem"
certificate = "tak/client.pem"
key = "tak/client.key"
presentation = "mx-a"
publish = true
```

Les chemins relatifs partent du dossier du fichier. Une clé ou une table inconnue est refusée.

| Réglage | Sens |
|---|---|
| `journal` | fichier du journal, dans un dossier existant ; ni créé ni lu par `check`. Ne pas créer de fichier vide à sa place |
| `rights` | fichier des droits ; le nœud doit y être enrôlé et pouvoir écrire sous `<cell>/obs/cot` |
| `matrix.node.identity` | clé du nœud |
| `matrix.transport.frame_bytes` | octets par trame, de 200 à 65 535. **À donner** (1200) : sans lui le défaut est 200, trop peu pour des objets CoT |
| `cot.cell` | cellule des objets CoT ; le théâtre vient du fichier des droits |
| `tak.connection` | identifiant du serveur, 1 à 32 octets : le même pour tous les nœuds reliés à ce serveur, différent d'un serveur à l'autre (voir ci-dessous) |
| `tak.address` | `hôte:port` |
| `tak.server_name` | nom que porte le certificat du serveur |
| `tak.authorities` | autorités de certification en PEM, les seules crues |
| `tak.certificate`, `tak.key` | identité du client (mTLS), les deux ou aucun ; clé non chiffrée |
| `tak.presentation` | nom envoyé au serveur à la connexion, facultatif |
| `tak.publish` | envoie les objets de mx au serveur ; exige `presentation`. Faux par défaut |

**`tak.connection`** dit de quel serveur vient un objet. Il est inscrit dans chaque observation
reçue de ce serveur et voyage avec elle jusqu'aux autres nœuds. À la publication, un objet qui
porte l'identifiant du serveur visé n'y est pas renvoyé, par ce nœud comme par un autre. D'où la
règle : deux serveurs qui partagent un identifiant ne reçoivent pas les objets l'un de l'autre, et
un serveur désigné par deux identifiants peut recevoir ses propres objets en double. Il
n'authentifie rien, et mx ne détecte pas un mauvais réglage.

`Config::from_toml` lit la même configuration depuis un texte, avec le dossier d'où partent les
chemins ; les contrôles et les erreurs sont les mêmes. Elle désigne toujours les clés et les
droits par des fichiers : les secrets restent hors de la configuration.

Sources TAK : section « Serveurs » de la documentation de `mx-adapter-cot`.

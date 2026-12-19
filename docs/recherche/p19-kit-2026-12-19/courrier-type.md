# Courrier type de prise de contact

À personnaliser : `[Prénom Nom]`, `[organisation]`, `[contexte observé]`. À envoyer par
l'utilisateur. Une version anglaise se traduit de celle-ci sans rien ajouter.

---

**Objet** : 45 minutes sur vos pertes de données quand le réseau tombe ?

Bonjour [Prénom Nom],

Je développe `mx`, une bibliothèque libre (Apache 2.0, Rust) qui synchronise des données entre
appareils de terrain quand le réseau est très dégradé : quelques kbit/s, beaucoup de pertes,
coupures de plusieurs jours, appareils qui peuvent être perdus ou volés. Elle se place au-dessus
d'un réseau existant (radio maillée, LoRa, IP) et ne le remplace pas.

J'ai vu que [contexte observé : un exercice, une publication, un déploiement]. Je cherche à
savoir si les problèmes que `mx` vise existent chez vous, **pas à vous vendre quoi que ce soit** :
le projet n'est pas prêt pour un déploiement, et je préfère l'apprendre maintenant si je me
trompe de problème.

En cinq lignes, ce que `mx` fait déjà (mesuré, `docs/RESULTATS.md` du dépôt) :

1. chaque donnée est signée par l'appareil qui l'écrit ;
2. deux équipes qui ont travaillé séparément retrouvent le même état à la reconnexion, sans
   serveur central, même quand leurs horloges ne sont pas synchronisées (testé jusqu'à une
   heure d'écart en simulation) ;
3. un appareil perdu ou volé peut être révoqué hors ligne, et ses écritures après la perte sont
   retirées de l'état de chaque appareil qui reçoit la révocation ;
4. une modification courante coûte quelques centaines d'octets sur le fil ;
5. le code est ouvert, sans dépendance propriétaire.

Ce qu'il ne fait pas encore : priorité de bout en bout, chiffrement, mesure sur microcontrôleur.

Accepteriez-vous un échange de 45 minutes dans les prochaines semaines ? Pour le préparer, un
**schéma de votre chaîne de communication** m'aiderait beaucoup, même à main levée : appareils,
radios ou liens, débits approximatifs, où vivent les données et qui les synchronise aujourd'hui.
Rien de confidentiel n'est nécessaire, et je ne publierai rien sans votre accord.

Merci,
[Signature]
Dépôt : [lien du dépôt public]

---

## Relance (J+10, une seule)

Bonjour [Prénom], je me permets une relance unique sur ma demande d'échange de 45 minutes sur
vos pertes de données en réseau dégradé. Si ce n'est pas le bon interlocuteur, un nom me rendrait
déjà service. Merci.

#!/bin/sh
# Lancé dans les conteneurs de préparation : crée les secrets d'un essai dans les volumes.
set -eu
umask 077

# Le port d'écoute d'un bout de lien, tel que `mx-node create` le pose, désigne une adresse.
adresses() {
    sed -e 's/127\.0\.0\.1:7400/10.214.1.2:7400/' -e 's/127\.0\.0\.1:7401/10.214.1.3:7401/' \
        -e 's/127\.0\.0\.1:7402/10.214.2.2:7402/' -e 's/127\.0\.0\.1:7403/10.214.2.3:7403/' \
        -e 's/127\.0\.0\.1:7404/10.214.3.2:7404/' -e 's/127\.0\.0\.1:7405/10.214.3.3:7405/' \
        -e 's/127\.0\.0\.1:7406/10.214.4.2:7406/' -e 's/127\.0\.0\.1:7407/10.214.4.3:7407/' "$1"
}

# Compose relance la préparation avec un service arrêté : un essai déjà prêt n'est pas refait.
noeuds() {
    [ ! -e /vol/a/.noeuds ] || return 0
    mx-node create /tmp/essai t1 c1 5
    cp -p /tmp/essai/admin/anchor.key /vol/admin/
    for n in a b c d e; do
        case $n in
        a) serveur=taky-a ;;
        d) serveur=taky-d ;;
        *) serveur=temoin-$n ;;
        esac
        adresses "/tmp/essai/$n/node.toml" >/tmp/essai/node.toml
        if grep -q '^[a-z]* = "127\.' /tmp/essai/node.toml; then
            echo "adresse non remplacée dans $n/node.toml" >&2
            exit 1
        fi
        cat >>/tmp/essai/node.toml <<FIN

[tak]
connection = "$serveur"
address = "$serveur:8089"
server_name = "$serveur"
authorities = "tak/ca.pem"
certificate = "tak/client.pem"
key = "tak/client.key"
presentation = "mx-$n"
publish = true
FIN
        cp -p "/tmp/essai/$n/identity.key" "/tmp/essai/$n/link.key" "/tmp/essai/$n/rights.toml" \
            /tmp/essai/node.toml "/vol/$n/"
    done
    : >/vol/a/.noeuds
}

# certificat NOM SUJET EXTENSION : signé par l'autorité de l'essai, clé non chiffrée.
certificat() {
    openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -noenc -subj "/CN=$2" \
        -keyout "/tmp/$1.key" -out "/tmp/$1.csr" 2>/dev/null
    printf 'basicConstraints=CA:FALSE\nkeyUsage=digitalSignature\n%s\n' "$3" >/tmp/ext
    openssl x509 -req -in "/tmp/$1.csr" -CA /tmp/ca.pem -CAkey /tmp/ca.key -CAcreateserial \
        -days 7 -extfile /tmp/ext -out "/tmp/$1.pem" 2>/dev/null
}

certificats() {
    [ ! -e /vol/a/.certificats ] || return 0
    # La clé de l'autorité reste dans /tmp, en mémoire, et disparaît avec ce conteneur.
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -noenc -subj /CN=mx-demo \
        -days 7 -keyout /tmp/ca.key -out /tmp/ca.pem 2>/dev/null
    for n in a b c d e; do
        case $n in
        a) serveur=taky-a ;;
        d) serveur=taky-d ;;
        *) serveur=temoin-$n ;;
        esac
        certificat client "mx-$n" extendedKeyUsage=clientAuth
        mkdir "/vol/$n/tak"
        cp /tmp/ca.pem /tmp/client.pem /tmp/client.key "/vol/$n/tak/"
        certificat server "$serveur" "extendedKeyUsage=serverAuth
subjectAltName=DNS:$serveur"
        certificat client "temoin" extendedKeyUsage=clientAuth
        mkdir "/vol/srv-$n/tak"
        cp /tmp/ca.pem /tmp/server.pem /tmp/server.key /tmp/client.pem /tmp/client.key "/vol/srv-$n/tak/"
        case $serveur in
        taky-*)
            cat >"/vol/srv-$n/taky.conf" <<FIN
[taky]
hostname = $serveur
node_id = mx-demo
bind_ip = 0.0.0.0
public_ip = $serveur
redis = false
root_dir = /tmp

[cot_server]
port = 8089
log_cot =

[ssl]
enabled = true
client_cert_required = true
ca = /vol/serveur/tak/ca.pem
cert = /vol/serveur/tak/server.pem
key = /vol/serveur/tak/server.key
FIN
            ;;
        esac
    done
    : >/vol/a/.certificats
}

"$1"

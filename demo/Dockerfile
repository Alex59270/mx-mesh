# Image locale, jamais publiée. Contexte : la racine du dépôt (voir .dockerignore).
FROM rust:1.101.0-slim-trixie@sha256:80ef3a39857119e38e07dec5b547e64e0834a0454a94786fd3b4addf82d18f97 AS construire
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY xtask xtask
RUN CARGO_BUILD_JOBS=6 cargo build --locked --release -p mx-node

FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979 AS noeud
LABEL mx.demo=1
# Un volume neuf reprend le propriétaire et le mode du dossier sur lequel il est monté.
RUN useradd --uid 10001 --create-home mx \
    && install -d -o mx -m 0700 /vol /vol/noeud /vol/admin /vol/a /vol/b /vol/c /vol/d /vol/e
COPY --from=construire /src/target/release/mx-node /usr/local/bin/mx-node
COPY demo/preparer.sh /demo/preparer.sh
USER mx

# Conteneur bref qui pose les coupures (`demo/liens.sh`) : seul à recevoir `NET_ADMIN`.
FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979 AS liens
LABEL mx.demo=1
RUN apt-get update && apt-get install -y --no-install-recommends iproute2 && rm -rf /var/lib/apt/lists/*

FROM python:3.13.18-slim-trixie@sha256:8ecf205d1da0963036b80808e1d91b2a92c6eb305ecf9e663b5b4934e33d0f1f AS outils
LABEL mx.demo=1
COPY demo/requirements.txt /demo/
RUN pip install --no-cache-dir --require-hashes --only-binary=:all: -r /demo/requirements.txt
# `taky` n'existe qu'en source et tire sa version d'un paquet de construction (`setuptools_scm`) :
# la version est écrite à sa place, pour ne rien ajouter à la liste des tiers.
ADD --checksum=sha256:976f4503d4728c618052ab0b1bae4a3f98360ede1e50863426f2fdff5bb530b2 \
    https://files.pythonhosted.org/packages/af/48/828b3b44ca859808d6fa2043d54e94632ef504a1e10e115e78c43d99f41c/taky-0.10.tar.gz /tmp/taky.tar.gz
RUN tar -xzf /tmp/taky.tar.gz -C /tmp \
    && sed -i -e 's/use_scm_version=True/version="0.10"/' -e '/setup_requires=/d' /tmp/taky-0.10/setup.py \
    && pip install --no-cache-dir --no-deps --no-build-isolation --no-index /tmp/taky-0.10 \
    && rm -rf /tmp/taky.tar.gz /tmp/taky-0.10 && pip check
RUN useradd --uid 10001 --create-home mx \
    && install -d -o mx -m 0700 /vol /vol/serveur /vol/a /vol/b /vol/c /vol/d /vol/e \
        /vol/srv-a /vol/srv-b /vol/srv-c /vol/srv-d /vol/srv-e
COPY demo/preparer.sh demo/temoin.py demo/passerelle.py /demo/
USER mx

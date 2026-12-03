FROM rust:1.93
# `trusted lint` et `trusted fmt` : composants absents de l'image officielle.
RUN rustup component add clippy rustfmt
# Registre et caches de cargo dans le HOME du conteneur (volume inscriptible) :
# le système de fichiers de l'image est en lecture seule.
ENV CARGO_HOME=/home/la-console/.cargo
# Borne côté conteneur (D3.7) : la commande s'arrête seule si la console a
# disparu. Ligne exigée par `la-console approve`.
COPY --from=busybox:1.37-musl /bin/busybox /usr/local/lib/la-console/timeout

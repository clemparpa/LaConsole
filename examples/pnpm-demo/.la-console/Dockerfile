FROM node:24-alpine
# pnpm installé dans l'image (même version que celle qui a écrit
# pnpm-lock.yaml) : l'image est en lecture seule dans le conteneur.
RUN npm install --global pnpm@11.5.2
# Borne côté conteneur (D3.7), ligne exigée par `la-console approve`.
COPY --from=busybox:1.37-musl /bin/busybox /usr/local/lib/la-console/timeout

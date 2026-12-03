# Démo pnpm (phase 3)

Petit projet Node géré par pnpm, pour essayer `trusted` sur une autre chaîne
d'outils que Rust (décision D3.9). Il sert aussi au job CI `container`.

```sh
la-console approve --root examples/pnpm-demo   # relire, puis construire l'image
la-console install --root examples/pnpm-demo   # pnpm install, avec réseau
la-console --root examples/pnpm-demo           # console de l'agent
```

Côté agent :

```
help trusted
trusted test
trusted test --file test/parse.test.js --tap
trusted test 2>&1 | grep fail
```

`node_modules` est un volume du moteur : le dossier reste vide sur l'hôte.
Si `pnpm-lock.yaml` change, `trusted` est refusé jusqu'au prochain
`la-console install`.

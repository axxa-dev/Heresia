# Website on Cloudflare

`heresia.axxa.dev` serves the stage of `site/build.py` as static assets of the `heresia-site` Worker; there is no Worker
code. The route is a custom domain, so Cloudflare creates the name's DNS record and certificate itself. The headers (the
pages' Content-Security-Policy with `frame-ancestors 'none'`, `nosniff`, `no-referrer`) come from the stage's `_headers`,
which `site/build.py` writes only when given `--site-url`.

## Stage and deploy

```sh
python3 site/build.py --output target/site-stage --site-url https://heresia.axxa.dev
npx wrangler deploy --config packaging/cloudflare/wrangler.jsonc --dry-run
npx wrangler deploy --config packaging/cloudflare/wrangler.jsonc
python3 site/check.py target/site-stage --http https://heresia.axxa.dev
```

`site/build.py` replaces only a previous build of its own. Going back is
`npx wrangler rollback --config packaging/cloudflare/wrangler.jsonc`.

Deploying needs the maintainer's explicit go-ahead, like any other publication.

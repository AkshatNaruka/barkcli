# barkcli — landing page

The marketing site for [barkcli](https://github.com/AkshatNaruka/barkcli), built
with Next.js and published on GitHub Pages: https://akshatnaruka.github.io/barkcli

## Development

```shell
npm install
npm run dev
```

## Deploy

Pushing changes under `landing-next/` or `web/` to `master` runs
`.github/workflows/pages.yml`, which builds a static export (`PAGES_BUILD=1`)
and publishes it to GitHub Pages. To deploy without a code change, run that
workflow from the Actions tab (workflow_dispatch).

Before building, `npm run build` runs the claims gate
(`scripts/check-claims.mjs --launch`): every feature on the site must be backed
by code and named tests.

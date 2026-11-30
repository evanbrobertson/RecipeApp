# Deploying

Crumb is a single Rust binary serving a static Astro frontend and SQLite files, so it needs one machine and one persistent volume. It runs on Fly.io. Only dev exists today; a production app will follow the same shape.

## Fly.io

Each app is one Fly Machine with a Fly volume. The hosted edition has two apps, set up by `deploy/fly/crumb.toml` and `deploy/fly/auth.toml`:

| App | What it runs | Address |
| --- | --- | --- |
| `crumb-dev` | Crumb, `AUTH_MODE=hosted`, data on `/data` | `https://crumb-dev.fly.dev` |
| `crumb-auth-dev` | the auth service (`auth/`), `auth.db` on `/data` | `crumb-auth-dev.internal:3100`, private network only: no `[http_service]`, so no public IP |

SQLite allows one machine: never scale either app beyond one. Dev stops when idle and starts on the next request; the auth app always runs. Fly sets `FLY_APP_NAME`, so Crumb trusts `Fly-Client-IP` and `X-Forwarded-Proto` from Fly's proxy (`TRUSTED_PROXY=fly` says so explicitly). Fly takes a daily snapshot of each volume and keeps 5.

### First deploy

```bash
fly apps create crumb-dev
fly apps create crumb-auth-dev
fly volumes create crumb_data -a crumb-dev -r iad -s 3
fly volumes create auth_data -a crumb-auth-dev -r iad -s 1

# The secret shared by both apps, and the auth service's own
secret=$(openssl rand -base64 32)
fly secrets set --stage -a crumb-auth-dev AUTH_INTERNAL_SECRET="$secret" BETTER_AUTH_SECRET="$(openssl rand -base64 32)"
fly secrets set --stage -a crumb-dev AUTH_INTERNAL_SECRET="$secret"
# Optional, on crumb-dev: ANTHROPIC_API_KEY (or OPENAI_/DEEPSEEK_), TYPESAFE_API_KEY, SENTRY_DSN,
# TERMS_ISSUES_TOKEN, HOSTED_HOME_OWNER. On crumb-auth-dev: EMAIL_FROM and SES_*, GOOGLE_*, APPLE_*

# The auth service first. --image deploys an image Main built; without it, Fly builds the Dockerfile
fly deploy auth -c deploy/fly/auth.toml --image ghcr.io/evanbrobertson/recipeapp-auth:main --ha=false
fly deploy . -c deploy/fly/crumb.toml --image ghcr.io/evanbrobertson/recipeapp:main --ha=false
```

After that, every master push deploys both apps (see [docs/RELEASING.md](./docs/RELEASING.md)). A different domain needs `fly certs add -a crumb-dev <domain>`, the DNS records it names, and `SITE_URL` set to it in both TOML files. Passkeys belong to that domain.

### With one password instead

For your own copy with one shared password (no auth app), deploy only `deploy/fly/crumb.toml` under your own app name, with `AUTH_MODE`, `AUTH_SERVICE_URL` removed from its `[env]` and `SITE_URL` set to your address, and set the password: `fly secrets set -a <app> APP_PASSWORD='something-long-and-random'`. Without `APP_PASSWORD` the app is public.

### Connect Claude

Open `https://<your-domain>/connect`, copy the connector URL (`https://<your-domain>/mcp`) and add it in Claude under **Settings → Connectors → Add custom connector**. Approve by signing in.

## Container user and Chromium's sandbox

The image runs Crumb and Chromium as the unprivileged `crumb` user (uid 10001). The container starts as root only so the entrypoint can `chown -R` the data directory (the volume mount path, or the folder of `DATABASE_PATH`) to `crumb` once, then it drops privileges for good. An existing volume with root-owned files keeps working with no manual step. If the volume refuses `chown`, the entrypoint says so and keeps running as root so nothing breaks. `CRUMB_RUN_AS_ROOT=1` skips the drop.

Chromium runs sandboxed. If your platform does not allow that, the logs show `Chromium couldn't start with its sandbox` and pages that need the browser fallback fail; set `BROWSER_NO_SANDBOX=1` to accept running it unsandboxed.

## Sign-in limits and sessions

Wrong passwords back off per client address and per account (five free tries for an account, ten for an address, then 2 s, 4 s, ... up to 15 minutes), on every sign-in path including the connector's approval page. In password mode the session cookie is signed with a key derived from `APP_PASSWORD` and a random secret kept in `session.secret` next to the database, so keep that file with the database. Deleting it signs everyone out.

## Notes

- **Moving existing recipes:** copy your old `sqlite.db` onto the volume as `recipes.db` (for example with
  `fly ssh sftp shell -a crumb-dev`). The schema upgrades itself on start and keeps recipes and cookbooks.
- **Backups:** Fly snapshots each volume daily and keeps 5 (`fly volumes snapshots list <volume id>`). SQLite
  runs in WAL mode, so a copy must hold `recipes.db`, `recipes.db-wal` and `recipes.db-shm` together, or run
  `sqlite3 recipes.db ".backup backup.db"`.
- **Changing the password** signs out every browser. Claude's connector keeps working until you remove it.
- **Sites that block scrapers:** pages are fetched with Firefox's and then Safari's TLS and HTTP/2
  fingerprint, which most bot filters accept (from a home connection; datacenter IPs are judged more
  harshly). The image also includes Chromium, and the app retries pages that are still blocked, or
  JavaScript-rendered, in a real headless browser. This gets past simple bot filters, but big
  bot-protection services (Cloudflare, DataDome) can still spot headless browsers and datacenter IPs. When
  that happens, paste the recipe text instead or ask Claude to save it. Chromium adds about 250 MB to the
  image and briefly uses 200–300 MB of RAM per blocked import. To skip it, set the Docker build arg
  `WITH_CHROMIUM=false` or set `BROWSER_SCRAPING=off`.
- The app is meant for one person or household and runs as a single instance. Don't scale it to multiple replicas, because SQLite lives on one volume.

## Hosted edition

The hosted edition (`AUTH_MODE=hosted`) adds a second app, `crumb-auth` ([`auth/`](./auth)), which runs [Better Auth](https://www.better-auth.com) for accounts, sessions and households. It keeps its own SQLite database (`auth.db`) on its own volume, and only Crumb's server talks to it, over Fly's private network: it has no public address. CI builds it from `auth/` beside the main image on every master commit (see [docs/RELEASING.md](./docs/RELEASING.md)).

Its variables (Fly secrets on the auth app; `SITE_URL` and `AUTH_DB_PATH` are in `deploy/fly/auth.toml`):

| Variable               | Value                                                                    |
| ---------------------- | ------------------------------------------------------------------------ |
| `SITE_URL`             | Crumb's public URL, e.g. `https://crumb.example.com` (cookies, links and passkeys) |
| `BETTER_AUTH_SECRET`   | A long random secret (`openssl rand -base64 32`)                         |
| `AUTH_INTERNAL_SECRET` | Another long random secret, also set on Crumb's app                      |
| `EMAIL_FROM`           | Optional. The sender, e.g. `Crumb <hello@crumb.example.com>`             |
| `SES_REGION`, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` | Optional. Amazon SES; with them, emails are sent and new accounts confirm their email |
| `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET` | Optional. Sign in with Google; redirect URL `{SITE_URL}/api/auth/callback/google` |
| `APPLE_CLIENT_ID`, `APPLE_TEAM_ID`, `APPLE_KEY_ID`, `APPLE_PRIVATE_KEY` | Optional. Sign in with Apple (Services ID, team, key id, `.p8` PEM); redirect URL `{SITE_URL}/api/auth/callback/apple` |

Crumb's app has `AUTH_MODE=hosted`, `AUTH_SERVICE_URL=http://crumb-auth-dev.internal:3100` and the same `AUTH_INTERNAL_SECRET`. Its own volume keeps each household's recipes (`households/{id}/recipes.db`) and the ids that link them to Better Auth (`accounts.db`).

Passkeys belong to `SITE_URL`'s domain: ones made on dev don't work on stable, and moving to another domain means everyone signs in with their password and adds them again.

Every household starts with an empty box. To give the recipes already in `recipes.db` to one account, set `HOSTED_HOME_OWNER` to its email before it first signs in.

# Deploying

Crumb is a single Rust binary serving a static Astro frontend and SQLite files, so it needs one machine and one persistent volume. It runs on Fly.io (dev, below) or Railway (production, after it).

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

## Railway

The repo includes `railway.json` (health check on `/api/health`).

These steps deploy straight from the GitHub repo, which is the simplest setup for your own copy. The hosted
Crumb instead runs prebuilt images from GHCR, with a dev environment and a manual promotion to production:
see [docs/RELEASING.md](./docs/RELEASING.md). With an image source, `railway.json` is not read, so its health
check is set on the service instead.

### 1. Create the service

- **Dashboard:** New Project → Deploy from GitHub repo → pick this repo.
- **CLI:**

  ```bash
  npm i -g @railway/cli
  railway login
  railway init
  railway up
  ```

Railway detects `railway.json` and builds with the Dockerfile.

### 2. Attach a volume (required)

Railway's filesystem is wiped on every deploy. Add a volume to the service (right-click the service →
**Attach volume**, or `railway volume add`). Any mount path works (for example `/data`): the app reads
`RAILWAY_VOLUME_MOUNT_PATH` and stores `recipes.db` there. If no volume is attached, the logs show a warning.

### 3. Set variables

| Variable                 | Value                                                                 |
| ------------------------ | --------------------------------------------------------------------- |
| `APP_PASSWORD`      | A long password. **Required**: without it the app is public           |
| `ANTHROPIC_API_KEY` | Optional. Turns on Wee Chef: it parses pasted text instead of the heuristic parser |
| `SITE_URL`          | Only needed with a custom domain (e.g. `https://recipes.example.com`) |

The older `NUXT_APP_PASSWORD`, `NUXT_ANTHROPIC_API_KEY`, `NUXT_ANTHROPIC_MODEL` and
`NUXT_PUBLIC_SITE_URL` names are still read as fallbacks.

```bash
railway variables --set APP_PASSWORD='something-long-and-random'
```

### 4. Generate a domain

Service → Settings → Networking → **Generate Domain**. The app listens on Railway's `PORT` automatically.

### 5. Connect Claude

Open `https://<your-domain>/connect`, copy the connector URL (`https://<your-domain>/mcp`) and add it in
Claude under **Settings → Connectors → Add custom connector**. Approve with your app password.

## Container user and Chromium's sandbox

The image runs Crumb and Chromium as the unprivileged `crumb` user (uid 10001). The container starts as root only so the entrypoint can `chown -R` the data directory (the volume mount path, or the folder of `DATABASE_PATH`) to `crumb` once, then it drops privileges for good. An existing volume with root-owned files keeps working with no manual step. If the volume refuses `chown`, the entrypoint says so and keeps running as root so nothing breaks. `CRUMB_RUN_AS_ROOT=1` skips the drop.

Chromium runs sandboxed. If your platform does not allow that, the logs show `Chromium couldn't start with its sandbox` and pages that need the browser fallback fail; set `BROWSER_NO_SANDBOX=1` to accept running it unsandboxed.

## Sign-in limits and sessions

Wrong passwords back off per client address and per account (five free tries for an account, ten for an address, then 2 s, 4 s, ... up to 15 minutes), on every sign-in path including the connector's approval page. In password mode the session cookie is signed with a key derived from `APP_PASSWORD` and a random secret kept in `session.secret` next to the database, so keep that file with the database. Deleting it signs everyone out.

## Notes

- **Moving existing recipes:** copy your old `sqlite.db` onto the volume as `recipes.db` (for example with
  `railway ssh`). The schema upgrades itself on start and keeps recipes and cookbooks.
- **Backups:** Railway volumes support backups. SQLite runs in WAL mode, so back up `recipes.db`,
  `recipes.db-wal` and `recipes.db-shm` together, or run `sqlite3 recipes.db ".backup backup.db"`.
- **Changing the password** signs out every browser. Claude's connector keeps working until you remove it.
- **Sites that block scrapers:** pages are fetched with Firefox's and then Safari's TLS and HTTP/2
  fingerprint, which most bot filters accept (from a home connection; datacenter IPs are judged more
  harshly). The image also includes Chromium, and the app retries pages that are still blocked, or
  JavaScript-rendered, in a real headless browser. This gets past simple bot filters, but big
  bot-protection services (Cloudflare, DataDome) can still spot headless browsers and datacenter IPs. When
  that happens, paste the recipe text instead or ask Claude to save it. Chromium adds about 250 MB to the
  image and briefly uses 200–300 MB of RAM per blocked import. To skip it, set the Docker build arg
  `WITH_CHROMIUM=false` (Railway: add it as a service variable) or set `BROWSER_SCRAPING=off`.
- The app is meant for one person or household and runs as a single instance. Don't scale it to multiple replicas, because SQLite lives on one volume.

## Hosted edition

The hosted edition (`AUTH_MODE=hosted`) adds a second service, `crumb-auth` ([`auth/`](./auth)), which runs
[Better Auth](https://www.better-auth.com) for accounts, sessions and households. Railway services can't share a
volume, so it keeps its own SQLite database on its own volume. Only Crumb's server talks to it, over Railway's
private network; don't give it a public domain.

1. **Add the service:** New → Docker image → `ghcr.io/evanbrobertson/recipeapp-auth:main` (dev) or `:stable`
   (production). CI builds it from `auth/` beside the main image on every master commit and promotes it with
   it (see [docs/RELEASING.md](./docs/RELEASING.md)); set the health check to `/health`. Name it `crumb-auth`,
   and set the GitHub variable `RAILWAY_AUTH_SERVICE=crumb-auth` so CI redeploys it too. For your own copy
   without GHCR, deploy from the repo with Settings → **Root Directory** `auth` instead (`auth/railway.json`).
2. **Attach a volume** to it (any mount path). It stores `auth.db` there.
3. **Set its variables:**

   | Variable               | Value                                                                    |
   | ---------------------- | ------------------------------------------------------------------------ |
   | `SITE_URL`             | Crumb's public URL, e.g. `https://crumb.example.com` (cookies, links and passkeys) |
   | `BETTER_AUTH_SECRET`   | A long random secret (`openssl rand -base64 32`)                         |
   | `AUTH_INTERNAL_SECRET` | Another long random secret, also set on Crumb's service                  |
   | `EMAIL_FROM`           | Optional. The sender, e.g. `Crumb <hello@crumb.example.com>`             |
   | `SES_REGION`, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` | Optional. Amazon SES; with them, emails are sent and new accounts confirm their email |
   | `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET` | Optional. Sign in with Google; redirect URL `{SITE_URL}/api/auth/callback/google` |
   | `APPLE_CLIENT_ID`, `APPLE_TEAM_ID`, `APPLE_KEY_ID`, `APPLE_PRIVATE_KEY` | Optional. Sign in with Apple (Services ID, team, key id, `.p8` PEM); redirect URL `{SITE_URL}/api/auth/callback/apple` |

4. **On Crumb's service**, set `AUTH_MODE=hosted`, `AUTH_SERVICE_URL=http://crumb-auth.railway.internal:3100`
   and the same `AUTH_INTERNAL_SECRET`. Crumb's own volume keeps each household's recipes
   (`households/{id}/recipes.db`) and the ids that link them to Better Auth (`accounts.db`).

Passkeys belong to `SITE_URL`'s domain: ones made on dev don't work on stable, and moving to another domain means
everyone signs in with their password and adds them again.

Every household starts with an empty box. To give the recipes already in `recipes.db` to one account, set
`HOSTED_HOME_OWNER` to its email before it first signs in.

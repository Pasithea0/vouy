# Vouy app downloads and updates

The canonical download host is `https://agents.vo.uy/`. The update feed and release files are also available at `https://vo.uy/agents/`; already-installed app versions continue checking that address.

The generated `site/` directory is served from `/var/www/vouy-agent/agents/`. Nginx serves it on `agents.vo.uy` as its document root and at `/agents/` on the existing `vo.uy` virtual host.

| URL on `agents.vo.uy` | File |
| --- | --- |
| `/` | `site/index.html` |
| `/install` | `site/install` |
| `/install.ps1` | `site/install.ps1` |
| `/wordmark.svg` | `site/wordmark.svg` |
| `/latest.json` | update feed |
| `/files/latest.txt` | latest CLI release version |
| `/files/<engine-version>/…` | CLI downloads and SHA-256 files |
| `/files/<app-version>/…` | desktop app downloads and SHA-256 files |

The server uses `/etc/nginx/conf.d/agents.vo.uy.conf` for the subdomain and the `vo.uy` virtual-host locations for the compatibility URL. After changing Nginx, run `sudo nginx -t` and reload it with `sudo systemctl reload nginx`.

Build the Linux AppImage and any platform app artifacts first. Then run `bun scripts/release.ts --add app/dist/Vouy-x86_64.AppImage --notes "Release notes" --out /tmp/vouy-agent-release` with `VOUY_SITE=https://agents.vo.uy`. CLI archives use the engine version directory; desktop apps use the app version directory. Copy the site and generated release feed into `/var/www/vouy-agent/agents/`; keep published versioned files immutable.

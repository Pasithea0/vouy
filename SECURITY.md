# Security Policy

## Supported Versions

Security fixes are applied to the latest release on `main`:

| Version | Supported |
| --- | --- |
| `0.1.x` (latest) | Yes |
| Older releases | No |

## Reporting a Vulnerability

Do not open a public GitHub issue for security vulnerabilities.

Instead, report vulnerabilities privately using [GitHub Security Advisories](https://github.com/mohameodo/vouy/security/advisories/new).

Include as much detail as possible:

- Affected component (Zig engine, desktop app, CLI, local server, MCP/provider bridge, or SDK)
- Vouy version and operating system
- Clear reproduction steps or proof of concept
- Potential impact and suggested fix (if you have one)

Never include real API keys, OAuth tokens, or personal credentials in reports.

## Response Timeline

- Acknowledgement: within 72 hours
- Initial assessment and triage: within 7 days
- Fix and coordinated disclosure: as soon as a verified patch is ready

## Security Principles

- API keys and tokens stay on the user's device and are never logged or transmitted to third-party telemetry services.
- Vouy includes no analytics or tracking.
- Permission checks, sandboxing, and update signature/SHA-256 verification are treated as security-critical paths.

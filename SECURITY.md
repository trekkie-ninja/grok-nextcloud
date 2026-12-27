# Security Policy

## Supported versions

| Version | Supported |
| --- | --- |
| 0.1.x | Yes |

Only the latest 0.1.x release line is supported with security fixes.

## Reporting a vulnerability

Please report security issues privately through GitHub Private Vulnerability Reporting:

https://github.com/trekkie-ninja/grok-nextcloud/security/advisories/new

Do not open a public issue for undisclosed vulnerabilities.

Include the affected version, a description of the issue, and reproduction steps if you have them. We aim to acknowledge reports within 7 days and to share a remediation plan or status update within 14 days.

## Scope notes

`grok-nextcloud` stores a Nextcloud app password and an MCP bearer token on the local machine. Treat those files as secrets. Reports about credential handling, path traversal, authentication bypass, or unintended network exposure are in scope.

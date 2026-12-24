# Security Policy

## Supported Versions

Security fixes are provided for the current stable major release series:

| Version | Supported |
| ------- | --------- |
| `1.x`   | Yes       |
| `< 1.0` | No        |

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues.**

Instead, report them privately using GitHub Security Advisories:

- <https://github.com/iangeldm/xlr8/security/advisories/new>

When submitting a report, please include as much detail as possible:

- Affected `xlr8` version and operating system.
- Steps to reproduce or a minimal proof of concept.
- Potential impact (e.g., command injection via escape sequences, clipboard or
  credential exposure, sandbox escape in the built-in browser).
- Suggested remediation, if you have one.

## Response Process

1. You will receive an acknowledgement on the private advisory thread within
   72 hours.
2. We will investigate, confirm severity, and work on a fix privately.
3. Once a patch is ready, we will publish a new release and coordinate public
   disclosure with you.

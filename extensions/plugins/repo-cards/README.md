# Repo Cards

A Serein port of Equicord's **GitHubRepos** plugin (upstream:
[EquicordPlus](https://github.com/Chaython/EquicordPlus) at commit
`81419e965380b30c5345c79097a1d9d7d2cbdad5`, `src/equicordplugins/githubRepos`,
GPL-3.0-or-later).

Upstream patches Discord's profile modal to add a GitHub tab listing a user's
public repositories with stars and language. Serein gives plugins no profile
DOM, so the port keeps the observable core — a user's public repositories with
stars, language and description from `api.github.com` — and re-expresses it
through the preview **network** capability:

- **Show a GitHub repo card** (message action): extracts the first
  `github.com/owner/repo` link in the selected message and shows a card with
  description, stars, forks, language, last-update date and link.
- **GitHub repository lookup** (panel): enter a GitHub username to list that
  user's newest public repositories, with their bio and repository count.

Every fetch is host-mediated: GET-only, confined to the declared
`https://api.github.com` origin, no credentials, 15-second timeout and a
48 KiB text body cap; the plugin never opens a connection. Requests are
answered by GitHub's public, unauthenticated API and share the account's IP
and `Serein-Extension/repo-cards` user agent with GitHub; rate limits are
reported to the user rather than retried. Capabilities:
`selected_message`, `network`.

# {name}

{description}

A team shop for [Mirador](https://github.com/SuperHomer/mirador): a git
repository of agent teams that Mirador browses and installs from.

## Install a team

```sh
mira shop add <this repository's URL>
mira team browse {name}
mira team install {name}/<team>
```

An install shows what each role may use before it installs anything, and
is pinned to the shop's commit.

## Add a team

1. `mira team export <team>` writes the team, its roles and their ways as
   `<team>.mirador-team.json`.
2. Put it in `teams/<team>/`, beside:
   - `README.md`: what the team is for, how to use it, what it needs;
   - `team.json`: `{ "version": "1.0.0", "description": "One line." }`;
   - `flow.json`: how the team works, which Mirador draws.
3. `mira shop check --write` checks the shop and writes `index.json`.
4. Raise a team's `version` whenever any of its files changes: the check
   on a pull request refuses a change that does not.

The files are specified in [Format (v1)](https://github.com/SuperHomer/mirador-teams#format-v1).

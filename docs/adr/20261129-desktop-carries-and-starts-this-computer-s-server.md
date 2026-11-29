# Desktop carries and starts this computer's server

Status: Accepted

## Context

Adroit Desktop is a client of Adroit Server, and by default it works with the
server on its own machine. Without one running, a fresh install opened to an
environment it could not reach, until the user installed Adroit Server and
started it by hand. Sessions on the server's machine run the `adroit` command,
so that machine needs the CLI too.

## Decision

Desktop carries Adroit Server and the Adroit CLI. When no server answers on
this computer, it starts the one it carries, detached from the window, and
links to it as it links to any server already running.

## Alternatives considered

- Leave installing and starting the server to the user. Every first run then
  fails, and the window's default environment depends on a step outside it.
- Register the server as a login service on first run. That changes the
  user's system without asking; it stays available as a choice the user makes
  on the server.

## Consequences

- A release of Desktop pins the server and the CLI it carries, and shipping a
  server fix to Desktop's users takes a Desktop release.
- A server started by the window outlives it, as a server the user started
  would.

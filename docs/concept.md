# Concept

This document describes what Adroit Desktop is for and the ideas every design
decision rests on. It is rewritten in place as the concept evolves; decisions
built on it are recorded as ADRs.

## What it is

The Adroit window: a desktop client of Adroit Server. It shows the work the
servers it is linked to hold — their environments, places, sessions and
terminals — and writes prompts in an embedded Neovim. Each server is an
environment, reached over Adroit Link: the one on this machine, and any number
on others.

## Who it is for

People who work with many coding agents at once, who live in Vim, and who want
to drive the agents on every machine they use from one window.

## Principles

- **The server holds the work.** The window keeps only what it shows. Closing
  it, or losing the network, ends nothing on any server.
- **Every environment is the same link.** This machine's server is reached the
  way a remote one is, through its socket instead of the network, its key
  registered with no pairing. A remote one pairs once with a six-digit code.
- **Writing is Neovim.** Prompts are written in a real Neovim, bundled with the
  app, with the user's own configuration.
- **Moving is Vim's grammar.** Every part of the window is reached and acted on
  from the keys. Nothing requires the mouse.
- **A change is sent once.** A change goes to a server under an ID and is kept
  until its outcome is known, so an answer lost on the way is reported as
  unknown and settled by the user, never guessed.

## What it does not do

- Run agents. The server runs them, wherever it is.
- Reach a server from outside its network. Tailscale and the like do that.
- Be an IDE. Files are read and written; language servers, builds and the like
  stay where the work is.

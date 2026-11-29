# This computer's server

The environments on this computer are served by its own Adroit Server, the one
of the work instance the environment names.

- When the window links to this computer and no server answers, it starts the
  Adroit Server the app carries, else the one found on `PATH`, and links to it
  once it answers. One that never answers is reported, and tried again as any
  lost link is.
- A server the window started keeps running after the window closes; the
  sessions in it go on.
- The server is started with the programs the app carries first on its `PATH`,
  so `adroit` in its sessions is the CLI the app carries.
- A server already running, started by the user or as a login service, is
  linked to as it is; the window starts nothing then.
- Only the default instance's server takes the network port paired machines
  reach; another instance's listens on a free one.

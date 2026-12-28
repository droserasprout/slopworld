# Remote connection

This page connects your browser, the desktop app or `slopctl` to a daemon on another machine.
First [install SlopWorld](linux.md) on that machine, and let the daemon [run after you log
out](linux.md#keep-it-running-after-you-log-out). The examples call the server `tank`.

By default the daemon listens only on its own machine. It has no HTTPS of its own, and its
token lets the holder run commands on the server, so reach it through something that encrypts
the connection. The simplest is an SSH tunnel.

## SSH tunnel

Forward a free local port to the daemon. Here it is 7719, because 7717 is a local daemon's
port and 7718 the sidecar's:

```sh
ssh -N -L 7719:127.0.0.1:7717 tank
```

While the tunnel is up, open `http://127.0.0.1:7719` and pair with the code from
`slopctl web pair` on the server.

## Tailscale or WireGuard

`slopctl` and the desktop app can also connect over an encrypted overlay network. Make the
daemon listen on the server's overlay address:

```sh
slopctl config set daemon.bind 100.101.102.103:7717   # on the server
systemctl --user restart slopd.service
```

Browsers cannot pair at that address. Tunnel to it with
`ssh -N -L 7719:100.101.102.103:7717 tank`, or use a proxy.

## HTTPS proxy

Put the daemon behind an HTTPS reverse proxy and set the public address in its
[`SLOPD_WEB_URL`](../reference/environment.md), such as `https://slopworld.example.org/`.
Pairing links then use it.

- Give SlopWorld a host name of its own. Any other page on the same origin can act as a
  paired browser and fully control the daemon.
- On an otherwise unused origin, a path such as `/slopworld/` works if the proxy strips it.
- Set the proxy's idle timeout above 30 seconds, for example 60 in nginx. See [Pacing and
  liveness](../reference/api.md#pacing-and-liveness).

## Browser access

Browsers pair over loopback, which includes an SSH tunnel, or at the HTTPS `SLOPD_WEB_URL`.
Plain HTTP to a LAN or overlay address is always refused.

## Connect slopctl

Save the server under a name on your own machine:

```sh
slopctl endpoint add tank http://127.0.0.1:7719
slopctl --endpoint tank status
```

The first command asks for a token. It is the `token` field in the server's endpoint file,
and `slopctl paths endpoint` on the server prints where that file is. Your copy is saved as
`endpoints/tank.toml`, and `slopctl endpoint list` shows all of them.

Behind a proxy with a path, include the path in the address, as in
`slopctl endpoint add demo https://example.org/slopd-demo`. The proxy must strip it.

## Standalone CLI

On a CI runner or an admin machine, install only `slopctl` and set `SLOPD_URL` and
`SLOPD_TOKEN`. Commands that show logs read the local machine's logs, not the server's.

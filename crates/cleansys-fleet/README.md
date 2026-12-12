# cleansys-fleet

Scan and clean **all your machines** from one place: an agent on every machine, any
number of controllers, over an MQTT broker. Built on
[church-actor](https://github.com/sorinirimies/church) (actors and nodes with
at-least-once, de-duplicated delivery) and the [CleanSys](../../README.md) engine.

```sh
cargo install cleansys-fleet

cleansys-fleet key                                   # once; copy ~/.config/cleansys/fleet.key (mode 600) to every machine
cleansys-fleet agent --broker mqtt.lan               # on every machine: scan only
cleansys-fleet agent --broker mqtt.lan --allow-clean --controller desk   # this machine may be cleaned by `desk`

cleansys-fleet status --broker mqtt.lan --machines laptop,nas,desk
cleansys-fleet scan   --broker mqtt.lan --machines laptop,nas --recommended
cleansys-fleet clean  --broker mqtt.lan --machines laptop,nas --recommended --name desk
```

`CLEANSYS_FLEET_BROKER`, `CLEANSYS_FLEET_MACHINES`, `CLEANSYS_FLEET_NAME` and
`CLEANSYS_FLEET_KEY_FILE` save typing. `--tls` talks to the broker over TLS (port 8883).
Any MQTT 3.1.1/5 broker works (Mosquitto, EMQX, `stem-mqtt-broker`).

## Safety

| Rule | Where it is decided |
|---|---|
| Every frame is signed with the shared key (HMAC-SHA256); without it a node can't even ask | the transport |
| Scanning is a dry run and open to every key holder | the machine |
| Cleaning is off; `--allow-clean` turns it on for the `--controller` nodes named | the machine, before the question reaches the engine |
| Never a root cleaner, never one riskier than `--max-risk` (`safe`; at most `moderate`: `caution` is never run remotely) | the machine |
| One question at a time per machine: two controllers never clean one machine at once | the agent is an actor |
| A question resent after a lost frame is asked once: no clean runs twice | church-actor de-duplication |

The key proves a frame came from *a* fleet member, and the name it claims is only as
trustworthy as every key holder: give the key only to your own machines.

## How it works

- `agent`: an actor per machine, exposed on its node as `cleansys` (`expose_ask_if`, so a
  refused question is answered at once and never queued).
- `fleet::Fleet`: a controller node that asks every machine side by side and reports
  each one as answered, denied or unreachable (switched off machines don't block the rest).
- `protocol`: versioned JSON questions (`hello`, `scan`, `clean`) and answers.

Tests run agents and controllers over church-actor's in-memory network (with lost and
repeated frames, two controllers at once, a stranger with another key) and the real
binary over a real broker started in the test, in sandboxed homes.

GPL-3.0-or-later.

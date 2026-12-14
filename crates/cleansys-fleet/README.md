# cleansys-fleet

Scan and clean **all your machines** from one place: an agent on every machine, any
number of controllers, over an MQTT broker. Built on
[church-actor](https://github.com/sorinirimies/church) (actors and nodes with
at-least-once, de-duplicated delivery) and the [CleanSys](../../README.md) engine.

```sh
cargo install cleansys-fleet

# once on every machine: make its identity (kept private, mode 600) and see who it is
cleansys-fleet identity                      # prints a `cleansys-fleet trust <name> <public identity>` line

# on the machines that should hear it (read the fingerprint out to be sure):
cleansys-fleet trust desk <public identity> --fingerprint 1a2b-3c4d-…

cleansys-fleet agent --broker mqtt.lan                                   # on every machine: scan only
cleansys-fleet agent --broker mqtt.lan --allow-clean --controller desk   # `desk` may clean this one

cleansys-fleet setup --broker mqtt.lan --machines laptop,nas,desk   # remember them: no flags afterwards, and the TUI/GUI/web screens use them
cleansys-fleet status                                                # or --broker … --machines … each time
cleansys-fleet scan   --broker mqtt.lan --machines laptop,nas --recommended
cleansys-fleet clean  --broker mqtt.lan --machines laptop,nas --recommended --name desk
cleansys-fleet watch  --broker mqtt.lan --machines laptop,nas   # live: a line whenever one goes up or down
cleansys-fleet peers                         # who this machine trusts; `untrust <name>` to revoke
```

`CLEANSYS_FLEET_BROKER`, `CLEANSYS_FLEET_MACHINES`, `CLEANSYS_FLEET_NAME` and
`CLEANSYS_FLEET_DIR` save typing. `--tls` talks to the broker over TLS (port 8883).
Any MQTT 3.1.1/5 broker works (Mosquitto, EMQX, `stem-mqtt-broker`); the broker is not
trusted with anything: it only carries sealed frames.

## Machines in cleansys itself

The TUI (`M`), the GUI (*🖧 Machines*, `⌘M`) and the web UI (`/machines`, `M`) show the saved fleet live and offer *Scan all* and *Clean…* (which asks first and names the machines). They draw one shared state machine (`panel::Panel`) over one controller (`client::Controller`), so they behave the same. With no fleet set up they say which command to run; nothing connects until one is. The web page offers cleaning only when the server listens on this machine only.

## Safety

| Rule | Where it is decided |
|---|---|
| Every machine has its own identity; frames are sealed per pair of machines (X25519 + ML-KEM-768, a key per frame, replays refused). Only machines trusted by name *and* identity are heard, and a machine can only speak in its own name | the transport (church-seal) |
| Scanning is a dry run and open to every key holder | the machine |
| Cleaning is off; `--allow-clean` turns it on for the `--controller` nodes named | the machine, before the question reaches the engine |
| Never a root cleaner, never one riskier than `--max-risk` (`safe`; at most `moderate`: `caution` is never run remotely) | the machine |
| One question at a time per machine: two controllers never clean one machine at once | the agent is an actor |
| A question resent after a lost frame is asked once: no clean runs twice | church-actor de-duplication, kept in a file across restarts |

`--controller desk` means *that* desk: an imposter calling itself `desk` holds another
identity, so the machine drops everything it sends. Trusting a machine is deliberate
(`trust`, with its fingerprint); `untrust` and restart the agent to revoke it.

## How it works

- `agent`: an actor per machine, exposed on its node as `cleansys` (`expose_ask_if`, so a
  refused question is answered at once and never queued).
- `fleet::Fleet`: a controller node that asks every machine side by side and reports
  each one as answered, denied or unreachable (switched off machines don't block the rest).
- `protocol`: versioned JSON questions (`hello`, `scan`, `clean`) and answers.

Delivery is also tested on church-sim's simulated network (`tests/sim.rs`): 300 seeds of 33 % loss, repeats and delays deliver every `clean` once; a cut shorter than the resend window is survived and a longer one is reported, never waited for; one seed is one repeatable run.

Tests run agents and controllers over church-actor's in-memory network (with lost and
repeated frames, two controllers at once, a stranger with another key) and the real
binary over a real broker started in the test, in sandboxed homes.

MIT OR Apache-2.0.

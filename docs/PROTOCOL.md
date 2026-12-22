# AndroLinx protocol, version 1

Every device is a peer. A peer listens on TCP port 47110 and may also dial
other peers; one connection per pair of devices carries everything.

## Transport and identity

- TLS 1.3 (1.2 accepted) with **mutual** authentication.
- Each device has a self-signed ECDSA P-256 certificate. Its **id** is the
  SHA-256 of the certificate in DER form, written as 64 hex digits.
- Certificate chains are not validated. The handshake proves the peer holds
  the key for the certificate it presents; the application then decides from
  the id whether that device is paired. Until both sides have accepted the
  pairing, only `hello`, `pair`, `ping` and `pong` are processed.
- When two devices dial each other at the same time, the connection dialed by
  the device with the smaller id (compared as hex strings) is kept.

## Discovery

mDNS service `_androlinx._tcp`, TXT records `id` (full id) and `name`.
Discovered devices that are already paired are dialed automatically. Others
are only listed. Addresses can also be entered by hand.

## Framing

```
u32  length of (type + payload), big endian, at most 4 MiB
u8   type
...  payload
```

| type | payload |
|------|---------|
| 1 | one JSON object, UTF-8, with a string field `t` naming the message |
| 2 | call audio: PCM, signed 16-bit little endian, 16 kHz, mono, normally 640 bytes (20 ms) |

Unknown frame types and unknown or malformed messages are skipped, so newer
peers can talk to older ones.

## Messages

| `t` | fields | meaning |
|-----|--------|---------|
| `hello` | `v`, `name`, `kind` (`linux`/`android`), `caps`, `trusted` | First message in each direction. `trusted` says whether the sender already has the receiver paired. May be sent again when name or capabilities change. |
| `pair` | `accept` | The user's decision on the sending device. `false` also unpairs. |
| `clip` | `mime` (`text/plain`), `text` | Text copied on the sender. At most 1 MiB. |
| `calls` | `calls`: list of `{id, state, number, name, incoming, conference, can}`, `audio`, `control` | Complete call list of a phone. `state` is `ringing`, `dialing`, `active` or `held`. `can` lists what is possible for that call now: `hold`, `unhold`, `merge`. `conference` marks several people merged into one call. `audio` is what the phone can do with call audio: `full`, `listen` or `none`. `control` says the phone controls each call by `id` (without it there is one call, and only the first four actions below). |
| `call` | `action`, `number`, `id`, `key` | Request to a phone: `answer`, `reject`, `hangup`, `dial` (with `number`); with `control` also `hold`, `unhold`, `merge` and `dtmf` (one `key` of `0-9*#`). `id` names the call; without it the phone picks the obvious one. Unholding a call while another is active swaps them. |
| `audio` | `on` | Ask a phone to route the current call's audio to the sender, or to take it back. |
| `audio_state` | `on`, `reason`, `mode` (`full`/`listen`) | The phone's answer; `reason` explains a refusal or a stop. |
| `query` | `what` (`contacts`, `call_log`) | Ask a phone for its contacts or its recent calls. |
| `data` | `what`, `list` or `error` | The answer. Contacts: `{name, starred, numbers: [{n, type}]}`. Calls, newest first, at most 200: `{number, name, type, time, duration}` with `type` one of `in`, `out`, `missed`, `rejected`, `blocked`, `voicemail`, `other`, `time` in ms since the epoch and `duration` in seconds. |
| `query` | `what` (`sms_threads`), or `what` (`sms_thread`) and `arg` (a thread id), `ref` | Ask a phone with the `sms` capability for its text message conversations, or for one of them. |
| `data` | `what`, `list` or `error` | Conversations, newest first, at most 100: `{thread, address, name, text, time, out, unread}` (the last message, and how many are unread). One conversation, oldest first, the latest 200 messages: `{text, time, out, failed}`. |
| `sms_send` | `to`, `text`, `ref` | Ask the phone to send a text message. Answered with `data` named `sms_send`: an empty `list` once the phone has sent it, or `error`. |
| `sms` | `address`, `name`, `text`, `time` | A text message arrived on the phone, at `time` by the phone's clock. Sent to devices with the `sms_client` capability. |
| `ping`, `pong` | | Sent every 8 s; 30 s of silence closes the connection. |

`ref` is a number the asking side chooses for a `query` or an `sms_send`. A
device with the `ref` capability repeats it in its `data`, so that several
questions at once get their own answers. A device without it answers in any
order: ask it one question of a kind at a time.

Capabilities (`caps`): `clipboard`, `telephony` (shares its own calls),
`telephony_client` (wants `calls` updates), `audio` (can carry call audio),
`sms` (shares its own text messages), `sms_client` (wants `sms` notices), `ref`
(repeats the `ref` of a question in its answer).

## Pairing code

Both devices show the same six digits, which the user compares:

```
d = SHA-256("androlinx-pair-v1" || min(idA, idB) || max(idA, idB))   (ids as 32 raw bytes)
code = (first 4 bytes of d as big endian u32) mod 1 000 000, zero padded
```

Test vector: ids of 32 bytes `0x01` and 32 bytes `0x02` give `744382`.

## Phone app and its shell helper

Local to the phone, not part of the network protocol. The helper listens on a
loopback TCP port and starts the app's `SyncService` with extras
`helper_port` and `helper_token`; the service is only startable by holders of
`android.permission.DUMP` (adb shell, system). The app connects, sends the
token and a newline, then both sides exchange `u8 type, u32 length, payload`:

| type | direction | payload |
|------|-----------|---------|
| 1 | helper to app | clipboard text |
| 2 | helper to app | call audio from the other party (same PCM format) |
| 3 | app to helper | audio to play into the call |
| 4 | app to helper | JSON command: `{"cmd":"audio_start"}` or `{"cmd":"audio_stop"}` |
| 5 | helper to app | JSON event: `{"ev":"hello","audio":"full"}`, `{"ev":"audio","on":true,"mode":"full"}`, `{"ev":"audio","on":false,"error":"..."}` |

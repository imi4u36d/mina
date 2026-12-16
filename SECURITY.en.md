# Security Policy

**English** | [简体中文](SECURITY.md)

## Reporting a vulnerability

Please do not open a public issue. Contact the maintainers through the repository host's private
vulnerability reporting channel, or use the maintainer contact recorded in repository history.

Include the affected version, reproduction steps and impact: can it read API keys, local files
or conversations, send requests to an unexpected host, execute commands, or crash the app?

You will get an initial reply within 48 hours. Please keep details private until a fix is
released.

## Security model

MINA is a desktop agent that makes outbound requests to model providers; it is not an inference
server. These boundaries explain most "findings":

1. **MINA listens on no local port.** It has no built-in inference gateway, control API or CLI
   service and never starts local inference engines. Local MIMI is simply an external HTTP
   provider configured by the user, defaulting to `http://127.0.0.1:9000/v1`; whether mimi is
   running, where it listens and how it authenticates are controlled by the separately running
   mimi instance.
2. **Outbound requests go only to saved providers.** Base URL and protocol come from Model
   Providers settings, and requests are sent by the Rust backend. Model output, tool results or
   remote responses must not redirect the destination host. Allowing local or self-hosted HTTP
   URLs is required for MIMI, Ollama and LM Studio.
3. **API keys stay on this machine.** The Rust backend writes keys to
   `~/Library/Application Support/MINA/providers.json` using atomic replacement and mode `0600`,
   and uses them only for that provider's authentication. A blank edit draft keeps the old key;
   only an explicit clear removes it. UI snapshots return only `hasApiKey` and a masked hint, never
   plaintext. Logs, errors, conversation history and diagnostics must not contain complete keys.
   Extra request headers may hold sensitive values and must not be logged either.
4. **Model responses are untrusted input.** OpenAI-compatible or Anthropic SSE streams, error
   bodies, tool calls and model output can be malformed or hostile. The UI renders within
   Markdown/text boundaries and never executes remote scripts or inline HTML. Parsers bound event
   size, field length and retry counts so infinite streams or oversized responses cannot exhaust
   the process.
5. **Generated media is untrusted local data.** Images, videos and audio returned by providers
   are written into MINA's support directory. The app generates file names and never accepts a
   provider-supplied path. The asset protocol is restricted to
   `~/Library/Application Support/MINA/**` and temporary directories, never arbitrary paths.
6. **The UI loads bundled assets and registered commands only.** Frontend events go only to the
   main webview, and the frontend can call only the `commands.rs` commands registered in `lib.rs`.
   Legacy engine, gateway, control API or CLI commands may remain in the source tree, but are no
   longer registered as callable capabilities.

## Known attack surface (reports welcome)

- **Key leakage or unintended destination.** API keys appearing in snapshots, logs, errors,
  chat exports or diagnostics, or requests sent to a host the user did not configure, are valid
  findings.
- **Provider configuration injection.** Header parsing, Base URL/protocol construction or
  redirect handling that injects arbitrary headers, overrides the auth target and redirects to an
  unintended host, is a valid finding.
- **Model output and tool-call parsing.** Malicious SSE, oversized fields, odd Unicode, malformed
  tool arguments or image/video/speech responses causing crashes, path traversal, arbitrary
  command execution or out-of-scope file writes are valid findings.
- **Markdown and link rendering.** Any remote model content that executes unbundled scripts,
  loads remote scripts or opens local resources through dangerous protocols is a valid finding.
- **Media and asset-protocol boundary.** Reading arbitrary files or writing outside the support
  directory through provider responses, reference images, pasted images or file names is a valid
  finding.
- **WebView and IPC boundary.** Anything that executes unbundled frontend scripts, bypasses Tauri
  command argument validation, or re-enables legacy engine start/stop or an unintended listening
  server through a legacy command is a valid finding.

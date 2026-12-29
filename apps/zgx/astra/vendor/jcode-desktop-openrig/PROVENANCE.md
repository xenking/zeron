# Jcode Desktop OpenRig

Source [xenking/jcode-desktop at 740849bc](https://github.com/xenking/jcode-desktop/tree/740849bcf3bc28f37e697d22ee303854e0c0de29/crates/jcode-desktop-openrig), MIT. See LICENSE.

The standalone manifest keeps the original dependencies. Unused captures were excluded and fixture host labels normalized. The client requires named peer origins and credentials in the operator's local OpenRig hosts.yaml, rejects arbitrary credential references from discovery and disables event redirects. Astra uses a selective inventory read, distinguishes runner outcomes and adds typed conversation and model requests. Keep these local changes and run parity and host isolation tests when updating.

The local Work adapter also reads one workflow trace from its verified origin. Preserve its bounded read transport, host checks and optional execution history decoding on upgrades. See [the field map](../../TRACE-OPENRIG.md).

Managed chat reads only the verified seat origin’s queue and human action feed. Keep the typed distinction between a versioned human answer and a runner permission. Writes still use the existing confirmed action and revision check.

The Zeron files adapter restricts relative API routes, methods, response sizes and image signatures. Keep token selection private, redirect following disabled and the first hop bound to local Core.

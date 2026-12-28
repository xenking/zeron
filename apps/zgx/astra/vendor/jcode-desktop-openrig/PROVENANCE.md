# Jcode Desktop OpenRig

Source [xenking/jcode-desktop at 740849bc](https://github.com/xenking/jcode-desktop/tree/740849bcf3bc28f37e697d22ee303854e0c0de29/crates/jcode-desktop-openrig), MIT. See LICENSE.

The standalone manifest keeps the original dependencies. Unused captures were excluded and fixture host labels normalized. The client requires named peer origins and credentials in the operator's local OpenRig hosts.yaml, rejects arbitrary credential references from discovery and disables event redirects. Astra uses a selective inventory read, distinguishes runner outcomes and adds typed conversation and model requests. Keep these local changes and run parity and host isolation tests when updating.

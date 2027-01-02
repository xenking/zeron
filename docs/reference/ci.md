# Zeron Jcode checks

[The workflow](../../.github/workflows/astra.yml) runs on push, pull request and manual dispatch. A new commit replaces older runs for the branch.

## Contract tests

From the repository root, run these checks with Python 3.

```sh
python3 scripts/ci/check-astra.py
python3 -BI apps/zgx/astra/fixtures/test_compare_tabs.py
```

The first check inspects the app sources and dependency boundaries. The second uses synthetic tab and memory measurements to test the comparison tool.

## Native macOS client

On macOS, install the pinned justrust client from the workflow. Run the following commands from the repository root.

```sh
scripts/ci/test-zgx.sh rust
scripts/ci/test-zgx.sh tests
scripts/ci/test-zgx.sh ui
```

The first command checks Rust targets and unit tests. The second runs the integration binaries, including the shared Luau tests. The last runs desktop acceptance cases. See the [native guide](../../apps/zgx/astra/README.md) for separate tests that need a display or a real peer.

The clean Mac job also launches a packaged app in a disposable runner. The verifier refuses to run against a developer's installed app.

## Android

The Android job installs the SDK, NDK and ARM64 Rust target pinned in the workflow. From `apps/android` it runs the following command.

```sh
ZERON_ANDROID_ABIS=arm64-v8a ./gradlew --max-workers=3 :app:assembleDebug :app:testDebugUnitTest
```

The debug artifact uses the development signing identity. The distribution APK is signed separately before publication.

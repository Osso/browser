# Browser

A Wayland browser built with GPUI and WPE WebKit. See the [Browser spec](docs/specs/browser.md) for supported features and local Cargo builds.

## Deploy with Release Manager (RM)

Use [Release Manager](docs/specs/browser.md#rm-deployment) for both targets: `desktop` on `aso` and `agent` on `agent-server`.

| Command | Result |
| --- | --- |
| `./deploy.sh build <variant>` | From a clean checkout, use locked dependencies and create a clean `target/rm/browser-<variant>-<full HEAD>` directory. |
| `./deploy.sh stage <variant>` | Use the manifest from the `HEAD` tree. Publish the build and stage its digest in RM without activating it. |
| `./deploy.sh deploy <variant>` | Stage the build, activate it and verify the result with RM status. Stop at the first failure. |
| `./deploy.sh activate <variant> DIGEST` | Activate the staged digest and automatically verify the result with RM status. |
| `./deploy.sh rollback <variant> DIGEST` | Roll back to the specified digest and automatically verify the result with RM status. |
| `./deploy.sh status <variant>` | Show RM status without changing the release. |

Before a build, put the osso-engine program that `deploy.sh` records at `target/osso-engine`. Use `desktop` for the thirteen-file bundle, which includes the [Halcyon image files](prototypes/wpe-webgpu/README.md#build-the-halcyon-image-for-rm), or `agent` for the four-file bundle. Use the published digest, not the commit ID, as `DIGEST`.

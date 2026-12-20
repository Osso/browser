# Browser

A Wayland browser built with GPUI and WPE WebKit. See the [Browser spec](docs/specs/browser.md) for supported features and local Cargo builds.

## Deploy with Release Manager (RM)

This is the [RM deployment contract](docs/specs/browser.md#rm-deployment). Use it with a `deploy.sh` that implements the RM commands. Do not use the old broker, local install, or local restart paths.

| Command | Result |
| --- | --- |
| `./deploy.sh build <variant>` | From a clean checkout, use locked dependencies and create a clean `target/rm/browser-<variant>-<full HEAD>` directory. |
| `./deploy.sh stage <variant>` | Use the manifest from the `HEAD` tree. Publish the build and stage its digest in RM without activating it. |
| `./deploy.sh activate <variant> DIGEST` | Activate the staged digest and automatically verify the result with RM status. |
| `./deploy.sh rollback <variant> DIGEST` | Roll back to the specified digest and automatically verify the result with RM status. |
| `./deploy.sh status <variant>` | Show RM status without changing the release. |

Use `desktop` for the ten-file bundle, which includes the [Halcyon image files](prototypes/wpe-webgpu/README.md#build-the-halcyon-image-for-rm), or `agent` for the three-file bundle. Use the published digest, not the commit ID, as `DIGEST`. Submit each signed operation once. The publish client prints only the digest; report job IDs where RM returns them.

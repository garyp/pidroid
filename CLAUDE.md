# Notes for Claude

## run.cloud (Android emulators)

- Upload apps with the `runcloud` CLI, not the run.cloud MCP upload tools. The MCP
  `create_app_upload` → `finish_app_upload` flow is broken: finish reports
  "No app with appId … exists" even after a good PUT.
- CLI setup in a cloud session (the proxy injects the real credential):

  ```bash
  npm i runcloud   # in a scratch dir
  export NODE_USE_ENV_PROXY=1 NODE_EXTRA_CA_CERTS=/root/.ccr/ca-bundle.crt RUN_CLOUD_API_KEY=rc_dummy
  npx runcloud asset push --name <name> --json <file.apk>
  ```

  `NODE_USE_ENV_PROXY=1` is required: Node's built-in fetch ignores HTTPS_PROXY otherwise.
- The asset id it prints works as the appId for the MCP `install_app` / `launch_app` tools
  and for `runcloud android ...` commands.
- run.cloud Android emulators run Android 16 (API 36, `sdk_gphone64_x86_64`, checked 2026-11-25).
  An APK with a higher minSdk fails to install, and run.cloud reports that failure as a
  misleading `api_origin_unavailable` error and ends the session.

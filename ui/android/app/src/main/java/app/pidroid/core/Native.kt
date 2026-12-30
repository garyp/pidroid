package app.pidroid.core

/**
 * JNI bindings into `pidroid-core` (`core/pidroid-core/src/jni/`). Every call returns JSON;
 * core failures are in the JSON, never thrown. Only [Core] calls [init].
 */
object Native {
    init {
        System.loadLibrary("pidroid_core")
    }

    /**
     * Installs the per-process core once: `{"dataDir","cacheDir","paused","mockOrigin"?,"anytypeTestPin"?}` -> status JSON.
     * Opens the key file through [bridge] (one Keystore call) and returns while the agent boots.
     * A second call returns the current status.
     */
    @JvmStatic
    external fun init(configJson: String, bridge: HostBridge): String

    /**
     * `{"status":"paused|starting|running|failed","error"?,
     * "plan":{"service","wakelockMs","alarmAtMs"}|null,"bootMs"}`.
     */
    @JvmStatic
    external fun status(): String

    /** Boots or wakes the agent in the background; returns the current status at once. */
    @JvmStatic
    external fun appOpened(): String

    /**
     * The awake cap's **Keep going** ([app.pidroid.notify.AwakeReceiver], device unlocked):
     * clears that pause and starts a new 60-minute window in the background; returns the
     * current status at once.
     */
    @JvmStatic
    external fun keepGoing(): String

    /**
     * The app process entered ([visible] true) or left the foreground (`ProcessLifecycleOwner`):
     * work with a UI attached is not capped. Returns at once.
     */
    @JvmStatic
    external fun uiVisible(visible: Boolean)

    /** Stores the provider key and boots the agent. Blocks: call it off the main thread. */
    @JvmStatic
    external fun setProviderKey(key: String): String

    /** The heartbeat alarm fired: wakes the agent (unless paused) and returns at once. */
    @JvmStatic
    external fun alarm()

    /**
     * Moves [src], a file staged directly inside `noBackupFilesDir/attachments-staging/` (F3), into
     * `/inbox/<kind>/<conversationId>/…` (`kind`: `attachments`, the only kind; share-in is deferred) under
     * [name], sanitized by Rust; the file belongs to conversation [conversationId].
     * `{"path"}` (the VFS path) or `{"error","message","notRunning"?}`; a staged [src] that is
     * not imported is deleted. Blocks.
     */
    @JvmStatic
    external fun importAttachment(kind: String, conversationId: String, name: String, src: String): String

    /** Runs a turn. Blocks: call it off the main thread. `{"outcome":"answered|parked"}` or `{"error"}`. */
    @JvmStatic
    external fun submit(text: String, requestId: String): String

    /**
     * The user's answer to approval [id] from its notification: allow or deny for [scope]
     * (`once`, `1h` or `always`). `{"ok":true}` or `{"error","code"}`; code `already_answered`
     * means it was answered already (done, not a failure). Blocks.
     */
    @JvmStatic
    external fun answerApproval(id: String, allow: Boolean, scope: String): String

    /**
     * The user picked tree [name] (registered by `SafTrees.add`): an `always` read grant on
     * `/shared/<name>`. Rust decides freshness: without that grant, every `/shared` grant left at
     * or below the path is revoked first; a re-pick keeps them. `{"id"}` or
     * `{"error","message","notRunning"?}`; needs a running agent. Blocks.
     */
    @JvmStatic
    external fun addSharedTree(name: String): String

    /**
     * Revokes every `/shared` grant at or below `/shared/<name>`. `{"revoked"}` or
     * `{"error","message","notRunning"?}`; needs a running agent. Blocks.
     */
    @JvmStatic
    external fun forgetSharedTree(name: String): String

    /**
     * Exports the running agent's data to [path], encrypted with [passphrase]; the user's keys and
     * sign-ins go in only when [includeKeys]. `{"databases","files","bytes"}` or `{"error","message","notRunning"?}`
     * (`message`: the readable text). Blocks.
     */
    @JvmStatic
    external fun exportTo(path: String, passphrase: String, includeKeys: Boolean): String

    /**
     * Closes the agent (bounded by the 15 s close timeout) and applies the all-off plan, before
     * the process exits for a restore. Status JSON or `{"error"}`. Blocks.
     */
    @JvmStatic
    external fun shutdown(): String

    /**
     * Checks [archive] as a restore would, changing nothing (staged under TMPDIR, the cache
     * dir); needs no core.
     * `{"databases","files","grants":[{"verb","path","sentence","mode"}],"keys":[name],"userFiles","conversations","skills":[name],"overlay","instructions","providers","mcpServers","defaultModel","limits","digest"}` (`digest`: the
     * archive file's SHA-256, hex) or `{"error","message"}` (`message` is for the user). Blocks.
     */
    @JvmStatic
    external fun inspectArchive(archive: String, passphrase: String): String

    /**
     * Replaces the parts [parts] (a JSON array of part ids) of the data in [dataDir] with
     * [archive]'s. The device's keys are kept; the archive's
     * are added under names the device does not have, sealed with the key [host] unwraps. Only the `:restore`
     * process calls it, after the main process exited: it fails while the data dir is locked.
     * [digest] is the one [inspectArchive] showed the user; if the archive's bytes changed
     * since, it fails ("The backup file changed after it was checked"). Same JSON as
     * [inspectArchive]. Blocks.
     */
    @JvmStatic
    external fun restore(
        host: HostBridge,
        dataDir: String,
        archive: String,
        passphrase: String,
        digest: String,
        parts: String,
    ): String

    /**
     * The Anytype bridge app [pkg] lost its binding (the death watch, `AnytypeHost`): Rust drops
     * the key and the endpoint, then reconnects. Returns at once; any thread but an upcall's (the
     * watch reports on the main thread).
     */
    @JvmStatic
    external fun anytypeLost(pkg: String)
}

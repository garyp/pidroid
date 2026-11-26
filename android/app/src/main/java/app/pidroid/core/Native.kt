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
     * Installs the per-process core once: `{"dataDir","paused","mockOrigin"?}` -> status JSON.
     * Opens the key file through [bridge] (one Keystore call) and returns while the agent boots.
     * A second call returns the current status.
     */
    @JvmStatic
    external fun init(configJson: String, bridge: HostBridge): String

    /**
     * `{"status":"paused|starting|running|missing_key|failed","error"?,
     * "plan":{"service","wakelockMs","alarmAtMs"}|null,"bootMs"}`.
     */
    @JvmStatic
    external fun status(): String

    /** Boots or wakes the agent in the background; returns the current status at once. */
    @JvmStatic
    external fun appOpened(): String

    /** Stores the provider key and boots the agent. Blocks: call it off the main thread. */
    @JvmStatic
    external fun setProviderKey(key: String): String

    /** The heartbeat alarm fired: wakes the agent (unless paused) and returns at once. */
    @JvmStatic
    external fun alarm()

    /** Runs a turn. Blocks: call it off the main thread. `{"outcome":"answered|parked"}` or `{"error"}`. */
    @JvmStatic
    external fun submit(text: String, requestId: String): String

    /**
     * The user picked tree [name] (registered by `SafTrees.add`): an `always` read grant on
     * `/shared/<name>`. Rust decides freshness: without that grant, every `/shared` grant left at
     * or below the path is revoked first; a re-pick keeps them. `{"id"}` or
     * `{"error","notRunning"?}`; needs a running agent. Blocks.
     */
    @JvmStatic
    external fun addSharedTree(name: String): String

    /**
     * Revokes every `/shared` grant at or below `/shared/<name>`. `{"revoked"}` or
     * `{"error","notRunning"?}`; needs a running agent. Blocks.
     */
    @JvmStatic
    external fun forgetSharedTree(name: String): String
}

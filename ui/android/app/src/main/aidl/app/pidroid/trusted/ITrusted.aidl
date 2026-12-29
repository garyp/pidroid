package app.pidroid.trusted;

/** The trusted process's interface (TrustedService). */
interface ITrusted {
    /** The process's pid. */
    int probe();

    /** Serves the trusted bundle over the two pipe ends; returns at once. Once per process. */
    void serve(in ParcelFileDescriptor input, in ParcelFileDescriptor output);
}

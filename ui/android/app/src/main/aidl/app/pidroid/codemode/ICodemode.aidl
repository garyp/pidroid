// A codemode script's VM (plan 2c Task 1b): CodemodeService implements it, CodemodeClient calls
// it once per process. Frames move through pipes, never in a Parcel.
package app.pidroid.codemode;

interface ICodemode {
    /**
     * Starts serving one script: reads frames from `input` and writes frames to the write end of
     * a reliable pipe (`ParcelFileDescriptor.createReliablePipe`), whose read end it returns at
     * once. The process exits when the run ends, on a `stop` frame, at the end of `input` and on
     * a bad frame. A second call throws.
     */
    ParcelFileDescriptor open(in ParcelFileDescriptor input);
}

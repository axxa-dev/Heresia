package ro.athena.api;

// A process the service started for an app. It is ended when the app's grant ends.
interface IAthenaProcess {
    // Where the app writes the process's standard input.
    ParcelFileDescriptor input();
    // Where the app reads its standard output.
    ParcelFileDescriptor output();
    // Where the app reads its standard error.
    ParcelFileDescriptor error();
    int waitFor();
    // Whether it ended within `millis`.
    boolean waitForMillis(long millis);
    // Its exit code; an IllegalStateException while it runs.
    int exitValue();
    boolean alive();
    void destroy();
}

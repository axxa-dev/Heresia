package ro.athena.api;

// What the service tells an app that attached. One way: the service never waits for the app.
oneway interface IAthenaClient {
    // Where the app stands, as `IAthenaService.standing` says it: at attach, and at every change after.
    void standing(long until);

    // The answer to `request(code)`.
    void answered(int code, boolean allowed);
}

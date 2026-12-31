package ro.athena.api;

import ro.athena.api.IAthenaClient;
import ro.athena.api.IAthenaProcess;
import ro.athena.api.IAthenaUserServiceConnection;

// Athena's own privileged service. An app gets it from the Athena app (see `Athena.connect` in this library), whenever it asks:
// nothing has to be declared, and no provider of the app's own is called. The caller is always the uid the kernel attached to
// the transaction; every call that does something is allowed only while the person allows that app in Athena, and is judged
// again at each call, so a grant that is revoked or runs out stops working at once.
interface IAthenaService {
    // The complete native API is version 1. The SDK and server ship together.
    int version();

    // "uid", "pid", "selinux", "sdk", "version" and "userServices" (true). Anyone may ask.
    Bundle describe();

    // Tell the service who the caller is, and where its answers go. `packageName` must be one of the caller's uid's packages. The
    // client is told where it stands at once and again at every change: allowed, refused, revoked, or a grant that ran out.
    void attach(String packageName, IAthenaClient client);

    // Where the caller stands now, without asking anyone: -1 not allowed and nobody is being asked (never asked, or the person said
    // no: `request` asks), 0 waiting for the person, otherwise allowed until that moment in milliseconds since the epoch
    // (Long.MAX_VALUE: until revoked).
    long standing();

    // Ask the person to allow the caller (attach first). The answer comes to the client's `answered`, with `code`; an app already
    // allowed or refused is answered at once.
    void request(int code);

    // Run `command` (no shell unless asked for) with the service's rights. `environment` and `directory` may be null.
    IAthenaProcess exec(in String[] command, in String[] environment, String directory);

    // The system service `name` ("package", "activity", …) as a Binder whose every call is made by this service, with the caller's
    // grant checked at each call. Use it as the real one: `IPackageManager.Stub.asInterface(binder)`.
    IBinder systemService(String name);

    // The same for any Binder the caller holds, for example one a system service returned.
    IBinder wrap(IBinder target);

    // A system property as this service reads it, or `fallback`.
    String systemProperty(String name, String fallback);

    // Set a system property with this service's rights.
    void setSystemProperty(String name, String value);

    // The attached caller's own APK supplies the Binder class. No daemon mode:
    // the last binding closing, process death or loss of the grant ends the worker.
    void bindUserService(String className, IAthenaUserServiceConnection connection);
    void unbindUserService(String className, IAthenaUserServiceConnection connection);
}

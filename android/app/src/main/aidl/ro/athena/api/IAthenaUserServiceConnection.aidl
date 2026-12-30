package ro.athena.api;

// One callback per binding. Client death releases the binding; disconnection is terminal.
oneway interface IAthenaUserServiceConnection {
    void connected(IBinder service);
    void disconnected();
}

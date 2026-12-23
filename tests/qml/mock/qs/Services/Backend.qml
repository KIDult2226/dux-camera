pragma Singleton
import QtQuick

QtObject {
    property bool connected: true
    property string version: "mock"
    property var handlers: ({})
    property var calls: []

    function call(method, params, callback) {
        calls.push({
            "method": method,
            "params": params,
            "callback": callback
        });
    }

    function subscribe(topic, handler) {
        const list = handlers[topic] || [];
        list.push(handler);
        handlers[topic] = list;
    }

    function emit(topic, data) {
        for (const handler of handlers[topic] || [])
            handler(data || {});
    }

    function lastCall(method) {
        for (let i = calls.length - 1; i >= 0; --i) {
            if (calls[i].method === method)
                return calls[i];
        }
        return null;
    }

    function takeCall(method) {
        const call = lastCall(method);
        if (!call)
            return null;
        calls = calls.filter(item => item !== call);
        return call;
    }

    function respond(method, result) {
        const call = takeCall(method);
        if (!call)
            return false;
        if (!result || typeof result !== "object")
            result = {};
        if (call.callback)
            call.callback(result);
        return true;
    }
}

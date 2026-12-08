package com.nekodroid.realflow;

/**
 * An app-defined interface with a <em>default method</em> — the
 * milestone-10 dispatch exercise. {@code MainActivity} implements
 * this interface but does NOT override {@link #greeting(String)}, so
 * every call to it must be resolved to this default body through the
 * receiver's interface closure. Before milestone 10 such a call fell
 * through to the VM's stub-success path and silently produced the
 * integer 0 instead of a greeting.
 */
public interface Greeter {

    default String greeting(String name) {
        return "Hello, " + name;
    }
}

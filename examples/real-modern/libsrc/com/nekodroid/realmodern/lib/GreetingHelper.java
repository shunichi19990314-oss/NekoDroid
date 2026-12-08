package com.nekodroid.realmodern.lib;

/**
 * A tiny "library" class compiled into {@code classes2.dex} (see
 * build.sh), so the app is a genuine multidex APK. Its only field is
 * initialized by a non-constant static initializer: the value is
 * built with a StringBuilder inside {@code <clinit>}, so nothing is
 * inlined by javac and nothing rides the DEX {@code static_values}
 * array — the VM has to actually run the initializer to learn the
 * value.
 */
public class GreetingHelper {

    public static final String PREFIX;

    static {
        StringBuilder sb = new StringBuilder();
        sb.append("Greeting from clinit #");
        sb.append(42);
        PREFIX = sb.toString();
    }
}

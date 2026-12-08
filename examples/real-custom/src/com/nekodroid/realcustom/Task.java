package com.nekodroid.realcustom;

/**
 * The app's own data class (see build.sh for the toolchain). Plain
 * fields plus a {@code toString()} composed in DEX — the list rows
 * render through it, which is what makes this app different from
 * the milestone-12 one: there the adapter was the framework's
 * {@code ArrayAdapter} over strings; here both the adapter and the
 * row type are the app's own classes.
 */
public class Task {

    public final long id;
    public final String title;
    public final boolean done;

    public Task(long id, String title, boolean done) {
        this.id = id;
        this.title = title;
        this.done = done;
    }

    @Override
    public String toString() {
        return (done ? "[x] " : "[ ] ") + title;
    }
}

package com.nekodroid.realcustom;

import android.content.Context;
import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;
import android.widget.TextView;

/**
 * An app-defined {@code BaseAdapter} over a {@code Task[]} (see
 * build.sh). Every method the list surface needs is implemented
 * here, in DEX: {@code getCount} / {@code getItem} /
 * {@code getItemId} drive the runtime's row snapshot, and row taps
 * report this adapter's real ids (the tasks' own {@code id}
 * fields, 101+, not row positions). {@code getView} builds the
 * row view the way a simple real adapter does; the emulator's
 * text renderer materialises rows from the item's
 * {@code toString()} instead of calling it, which the README
 * states openly.
 */
public class TaskAdapter extends BaseAdapter {

    private final Context context;
    private final Task[] tasks;

    public TaskAdapter(Context context, Task[] tasks) {
        this.context = context;
        this.tasks = tasks;
    }

    @Override
    public int getCount() {
        return tasks.length;
    }

    @Override
    public Object getItem(int position) {
        return tasks[position];
    }

    @Override
    public long getItemId(int position) {
        return tasks[position].id;
    }

    @Override
    public View getView(int position, View convertView, ViewGroup parent) {
        TextView row = new TextView(context);
        row.setText(getItem(position).toString());
        return row;
    }
}

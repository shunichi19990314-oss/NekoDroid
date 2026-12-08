package com.nekodroid.reallist;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.DialogInterface;
import android.os.Bundle;
import android.view.View;
import android.widget.AdapterView;
import android.widget.ArrayAdapter;
import android.widget.ListView;
import android.widget.TextView;

import java.util.ArrayList;

/**
 * A seventh real Android app (see build.sh for the toolchain), built
 * to exercise the list-shaped framework surface: a ListView whose
 * rows come from an ArrayAdapter over an ArrayList, row taps
 * delivered to an OnItemClickListener, and an AlertDialog (built
 * with the fluent Builder) confirming each deletion. The positive
 * button removes the note from the same list the adapter reads
 * through to, bumps a deletion counter, and the list re-renders;
 * the negative button is listener-less (null), as real apps often
 * leave it — it only dismisses.
 *
 * The fields are package-private so the anonymous listeners read
 * them directly (no synthetic access$ methods), keeping the DEX
 * surface exactly the opcodes the VM already implements.
 */
public class MainActivity extends Activity {

    ArrayList<String> notes;
    ArrayAdapter<String> adapter;
    TextView countView;
    int deletions;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.main);

        countView = (TextView) findViewById(R.id.count);
        ListView list = (ListView) findViewById(R.id.notes_list);

        notes = new ArrayList<String>();
        notes.add("Buy milk");
        notes.add("Call mom");
        notes.add("Read book");

        adapter = new ArrayAdapter<String>(
                this, android.R.layout.simple_list_item_1, notes);
        list.setAdapter(adapter);
        list.setOnItemClickListener(new AdapterView.OnItemClickListener() {
            @Override
            public void onItemClick(AdapterView<?> parent, View view,
                                    int position, long id) {
                askDelete(position);
            }
        });
    }

    void askDelete(final int position) {
        new AlertDialog.Builder(this)
                .setTitle("Delete note")
                .setMessage("Delete this note?")
                .setPositiveButton("Delete", new DialogInterface.OnClickListener() {
                    @Override
                    public void onClick(DialogInterface dialog, int which) {
                        notes.remove(position);
                        adapter.notifyDataSetChanged();
                        deletions++;
                        countView.setText("Deleted: " + deletions);
                    }
                })
                .setNegativeButton("Cancel", null)
                .show();
    }
}

package com.nekodroid.realcustom;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.AdapterView;
import android.widget.ListView;
import android.widget.TextView;

/**
 * An eighth real Android app (see build.sh for the toolchain),
 * built to exercise the milestone-13 surface:
 *
 * <ul>
 *   <li>a {@code ListView} whose adapter is the app's own
 *       {@code BaseAdapter} subclass (not the framework's
 *       {@code ArrayAdapter}), backed by an array of the app's own
 *       data class — rows come from the adapter's real
 *       {@code getCount} / {@code getItem} and render through the
 *       data class's DEX {@code toString()};</li>
 *   <li>row taps whose {@code id} argument is the adapter's real
 *       {@code getItemId} (the task's own id, 101+), shown in the
 *       status line;</li>
 *   <li>array type checks in {@code onCreate} whose results land
 *       in the status line: covariant array {@code instanceof}
 *       ({@code String[]} vs {@code Object[]} / {@code Integer[]})
 *       and a bad array cast caught as a
 *       {@code ClassCastException}.</li>
 * </ul>
 *
 * The fields are package-private so the anonymous listener reads
 * them directly (no synthetic access$ methods), keeping the DEX
 * surface to opcodes the VM already implements.
 */
public class MainActivity extends Activity {

    TextView status;
    Task[] tasks;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.main);

        status = (TextView) findViewById(R.id.status);
        ListView list = (ListView) findViewById(R.id.task_list);

        tasks = new Task[]{
                new Task(101, "Buy milk", true),
                new Task(102, "Call mom", false),
                new Task(103, "Read book", false),
        };
        TaskAdapter adapter = new TaskAdapter(this, tasks);
        list.setAdapter(adapter);
        list.setOnItemClickListener(new AdapterView.OnItemClickListener() {
            @Override
            public void onItemClick(AdapterView<?> parent, View view,
                                    int position, long id) {
                status.setText("tapped id=" + id);
            }
        });

        status.setText(arrayChecks());
    }

    /**
     * Array assignability checks (milestone 13). The casts and
     * instanceof tests route through {@code Object} where javac
     * requires it (a direct {@code String[]} → {@code Integer[]}
     * test is a compile-time error; through {@code Object} it is
     * the runtime check this app exists to exercise).
     */
    String arrayChecks() {
        String[] names = new String[]{"a", "b"};
        Object asObject = names;
        boolean a = names instanceof Object[];      // true: covariance
        boolean b = asObject instanceof String[];   // true: exact type
        boolean c = asObject instanceof Integer[];  // false: sibling
        boolean d = names instanceof Cloneable;     // true: array supertype
        String cast;
        try {
            Integer[] bad = (Integer[]) asObject;   // throws at runtime
            cast = "no-throw " + bad.length;
        } catch (ClassCastException e) {
            cast = "cast-caught";
        }
        return "checks: " + a + "," + b + "," + c + "," + d + "," + cast;
    }
}

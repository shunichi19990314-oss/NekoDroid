package com.nekodroid.realflow;

import android.app.Activity;
import android.content.Intent;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.TextView;
import android.widget.Toast;

/**
 * The launcher screen of the milestone-10 flow app (see build.sh for
 * the toolchain). It exercises, in one small arc:
 *
 * <ul>
 *   <li>an interface <b>default method</b> ({@link Greeter#greeting})
 *       for the title text — this class implements the interface but
 *       never overrides the method;</li>
 *   <li>a real {@code synchronized} block guarding the open counter
 *       (monitor-enter / monitor-exit opcodes);</li>
 *   <li>{@code startActivityForResult} to {@link EditorActivity}, with
 *       the edited string coming back through
 *       {@link #onActivityResult};</li>
 *   <li>the lifecycle callbacks {@code onPause} / {@code onResume} /
 *       {@code onActivityResult}, each appending a token to a
 *       SharedPreferences "life" log so the ordering is observable
 *       from outside;</li>
 *   <li>a {@link Toast} when the result arrives.</li>
 * </ul>
 */
public class MainActivity extends Activity implements Greeter {

    static final int REQUEST_EDIT = 7;
    static final String EXTRA_EDITED = "com.nekodroid.realflow.EDITED";

    private TextView title;
    private TextView status;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        appendLife("create");
        setContentView(R.layout.main);

        title = (TextView) findViewById(R.id.title);
        status = (TextView) findViewById(R.id.status);

        // The greeting comes from the Greeter default method: this
        // call goes through the interface-typed reference, and the
        // string concatenation inside the default body is
        // StringConcatFactory (default javac settings).
        Greeter greeter = this;
        title.setText(greeter.greeting("World"));

        // A real synchronized block (monitor-enter/exit) guarding the
        // counter, exactly the shape ordinary code uses.
        int opens;
        synchronized (this) {
            SharedPreferences prefs = getSharedPreferences("flow", MODE_PRIVATE);
            opens = prefs.getInt("opens", 0) + 1;
            prefs.edit().putInt("opens", opens).commit();
        }
        status.setText("opens=" + opens);

        Button edit = (Button) findViewById(R.id.edit_button);
        edit.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                Intent intent = new Intent(MainActivity.this, EditorActivity.class);
                startActivityForResult(intent, REQUEST_EDIT);
            }
        });
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        appendLife("result");
        if (requestCode == REQUEST_EDIT && resultCode == RESULT_OK && data != null) {
            String edited = data.getStringExtra(EXTRA_EDITED);
            // This time the default method is called through the
            // class-typed reference (invoke-virtual shape).
            title.setText(greeting(edited));
            Toast.makeText(this, "Saved: " + edited, Toast.LENGTH_SHORT).show();
        }
    }

    @Override
    protected void onPause() {
        super.onPause();
        appendLife("pause");
    }

    @Override
    protected void onResume() {
        super.onResume();
        appendLife("resume");
    }

    /** Append a token to the lifecycle log kept in SharedPreferences. */
    private void appendLife(String token) {
        SharedPreferences prefs = getSharedPreferences("flow", MODE_PRIVATE);
        String life = prefs.getString("life", "") + token + ";";
        prefs.edit().putString("life", life).commit();
    }
}

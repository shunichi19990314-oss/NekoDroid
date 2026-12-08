package com.nekodroid.reallayout;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.EditText;
import android.widget.TextView;

/**
 * A second real Android app (see build.sh for the toolchain), built to
 * exercise the parts of the framework surface a hand-built view tree
 * cannot: an XML layout inflated from the compiled resources, views
 * looked up with findViewById, an EditText the user types into, and a
 * Button whose click listener reads the input and rewrites the title.
 *
 * The fields are package-private so the anonymous listener reads them
 * directly (no synthetic access$ methods), keeping the DEX surface
 * exactly the opcodes the VM already implements.
 */
public class MainActivity extends Activity {

    TextView title;
    EditText nameInput;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.main);

        title = (TextView) findViewById(R.id.title);
        nameInput = (EditText) findViewById(R.id.name_input);
        Button greet = (Button) findViewById(R.id.greet_button);
        greet.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                title.setText("Hello, " + nameInput.getText().toString() + "!");
            }
        });
    }
}

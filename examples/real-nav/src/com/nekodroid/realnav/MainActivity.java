package com.nekodroid.realnav;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;

/**
 * The launcher screen of the milestone-9 navigation app (see
 * build.sh for the toolchain). One button: it composes a message
 * (the sender name comes from the string resources, through
 * {@code Context.getString}), puts it into an explicit
 * {@link Intent} as a String extra, and starts
 * {@link DetailActivity} with it.
 *
 * The {@code DetailActivity.class} literal is the point of the
 * exercise on the VM side: it is a {@code const-class} instruction
 * feeding {@code Intent.<init>(Context, Class)}.
 */
public class MainActivity extends Activity {

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.main);

        Button go = (Button) findViewById(R.id.go_button);
        go.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                String message = "Hello from " + getString(R.string.sender_name);
                Intent intent = new Intent(MainActivity.this, DetailActivity.class);
                intent.putExtra(DetailActivity.EXTRA_MESSAGE, message);
                startActivity(intent);
            }
        });
    }
}

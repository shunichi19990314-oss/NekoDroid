package com.nekodroid.realnav;

import android.app.Activity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.widget.TextView;

/**
 * The second screen of the milestone-9 navigation app. It reads the
 * String extra off the intent that started it
 * ({@code getIntent().getStringExtra(...)}) and shows it, and it
 * keeps a visit counter in {@code SharedPreferences}: every time
 * this activity is created the counter goes up by one, so going
 * Back and tapping Go again shows the next number. The counter is
 * what proves the preferences store is shared across activities
 * (and survives the first DetailActivity instance being destroyed).
 */
public class DetailActivity extends Activity {

    public static final String EXTRA_MESSAGE = "com.nekodroid.realnav.MESSAGE";

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.detail);

        TextView message = (TextView) findViewById(R.id.message);
        TextView visits = (TextView) findViewById(R.id.visits);

        message.setText(getIntent().getStringExtra(EXTRA_MESSAGE));

        SharedPreferences prefs = getSharedPreferences("visits", MODE_PRIVATE);
        int count = prefs.getInt("count", 0) + 1;
        prefs.edit().putInt("count", count).commit();
        visits.setText("visits=" + count);
    }
}

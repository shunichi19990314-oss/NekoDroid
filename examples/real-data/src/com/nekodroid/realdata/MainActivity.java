package com.nekodroid.realdata;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.EditText;
import android.widget.TextView;
import android.widget.Toast;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;

/**
 * A tiny word-counter: onCreate seeds a word list (with duplicates),
 * counts occurrences in a HashMap, walks the sorted key set and
 * renders a String.format summary. The button parses the EditText
 * as an int and doubles it; a non-number raises NumberFormatException,
 * which the app catches and reports with a Toast.
 *
 * Everything here is the milestone-11 core-library surface:
 * ArrayList, HashMap + keySet, Collections.sort, String.format,
 * Integer.parseInt/valueOf (autoboxing), String.trim.
 */
public class MainActivity extends Activity {

    private TextView summary;
    private EditText numberInput;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.main);
        summary = (TextView) findViewById(R.id.summary);
        numberInput = (EditText) findViewById(R.id.number_input);
        Button button = (Button) findViewById(R.id.double_button);

        List<String> words = new ArrayList<String>();
        words.add("ant");
        words.add("bee");
        words.add("ant");
        words.add("cat");
        words.add("bee");
        words.add("ant");

        HashMap<String, Integer> counts = new HashMap<String, Integer>();
        for (String w : words) {
            Integer c = counts.get(w);
            counts.put(w, c == null ? Integer.valueOf(1) : Integer.valueOf(c.intValue() + 1));
        }

        List<String> keys = new ArrayList<String>(counts.keySet());
        Collections.sort(keys);

        StringBuilder sb = new StringBuilder();
        for (String k : keys) {
            if (sb.length() > 0) {
                sb.append(' ');
            }
            sb.append(String.format("%s:%d", k, counts.get(k)));
        }
        summary.setText(sb.toString());

        button.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                String text = numberInput.getText().toString().trim();
                try {
                    int n = Integer.parseInt(text);
                    summary.setText(String.format("%d x2 = %d", n, n * 2));
                } catch (NumberFormatException e) {
                    Toast.makeText(
                                    MainActivity.this,
                                    "Not a number: " + text,
                                    Toast.LENGTH_SHORT)
                            .show();
                }
            }
        });
    }
}

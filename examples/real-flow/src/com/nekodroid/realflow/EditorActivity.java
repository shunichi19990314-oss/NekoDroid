package com.nekodroid.realflow;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.widget.Button;
import android.widget.EditText;

/**
 * The editor screen of the milestone-10 flow app. The Done button's
 * listener is a <em>lambda</em> (kept as {@code invoke-custom} by the
 * {@code --no-desugaring} d8 flags, like real-modern): it reads the
 * EditText, packages the text into a result Intent, calls
 * {@code setResult(RESULT_OK, intent)} and {@code finish()}es — the
 * arc that delivers {@code MainActivity.onActivityResult}.
 */
public class EditorActivity extends Activity {

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.editor);

        EditText input = (EditText) findViewById(R.id.input);
        Button done = (Button) findViewById(R.id.done_button);
        done.setOnClickListener(v -> {
            Intent data = new Intent();
            data.putExtra(MainActivity.EXTRA_EDITED, input.getText().toString());
            setResult(RESULT_OK, data);
            finish();
        });
    }
}

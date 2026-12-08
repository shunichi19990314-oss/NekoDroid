package com.nekodroid.realhello;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

/**
 * A minimal but genuinely real Android app: written in Java, compiled
 * with javac, dexed with d8, packaged and signed with the Android SDK
 * build-tools (see build.sh). No AndroidX, no XML layouts — the UI is
 * built programmatically so the APK exercises exactly the framework
 * surface the NekoDroid HLE implements: Activity.onCreate dispatch,
 * StringBuilder text composition, long arithmetic, try/catch, and a
 * LinearLayout/TextView/Button view tree passed to setContentView.
 */
public class MainActivity extends Activity {

    // A field initializer: javac emits this into <init> as a
    // const-wide + iput-wide, so the expected sum below only comes
    // out right if the VM really executes the DEX constructor
    // (milestone 6) instead of stubbing every <init>.
    private final long base = 5000000007L;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        // Wide arithmetic: the accumulator exceeds 2^32, so this only
        // works if long values survive DEX-to-DEX register pairs.
        long acc = base * 3 - 100;

        // A real try/catch: denom is 0 at runtime (-1 + 0 + 1), which
        // javac cannot constant-fold, so the division really throws.
        String caught;
        try {
            int denom = 0;
            for (int i = 0; i < 3; i++) {
                denom += i - 1;
            }
            int boom = 42 / denom;
            caught = "no-throw " + boom;
        } catch (ArithmeticException e) {
            caught = e.getMessage();
        }

        StringBuilder sb = new StringBuilder();
        sb.append("Real APK: sum=").append(acc);
        sb.append(" caught=").append(caught);

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);

        final TextView tv = new TextView(this);
        tv.setText(sb.toString());
        root.addView(tv);

        Button button = new Button(this);
        button.setText("Tap me");
        button.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                tv.setText("Tapped!");
            }
        });
        root.addView(button);

        setContentView(root);
    }
}

package com.nekodroid.realmodern;

import android.app.Activity;
import android.os.Bundle;
import android.widget.Button;
import android.widget.TextView;

import com.nekodroid.realmodern.lib.GreetingHelper;

/**
 * A third real Android app (see build.sh for the toolchain), compiled
 * with DEFAULT javac settings — no {@code -source 8} — so the DEX
 * contains the invokedynamic constructs every modern APK ships with:
 *
 * <ul>
 *   <li>a lambda {@code OnClickListener} (invoke-custom /
 *       LambdaMetafactory), capturing the title TextView;</li>
 *   <li>string concatenation with {@code +} (invoke-custom /
 *       StringConcatFactory.makeConcatWithConstants);</li>
 *   <li>a read of {@code GreetingHelper.PREFIX}, a static field whose
 *       value is built by a non-constant {@code <clinit>} in a class
 *       that lives in {@code classes2.dex} (multidex).</li>
 * </ul>
 */
public class MainActivity extends Activity {

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.main);

        TextView title = (TextView) findViewById(R.id.title);
        Button tap = (Button) findViewById(R.id.tap_button);

        // sget-object on a classes2.dex class: runs its <clinit>.
        title.setText(GreetingHelper.PREFIX);

        // A lambda listener: javac emits invoke-custom
        // (LambdaMetafactory) whose implementation is the synthetic
        // lambda$onCreate$0 method; the string concatenation inside
        // is StringConcatFactory invokedynamic, not StringBuilder.
        tap.setOnClickListener(v -> title.setText("Tapped: " + GreetingHelper.PREFIX + "!"));
    }
}

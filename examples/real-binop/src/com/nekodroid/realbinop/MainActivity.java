package com.nekodroid.realbinop;

import android.app.Activity;
import android.os.Bundle;
import android.widget.TextView;

/**
 * A ninth real Android app (see build.sh for the toolchain), built
 * for exactly one purpose: to make d8 emit genuine three-register
 * (format 23x) Dalvik binops — add-int, mul-long, add-float,
 * mul-double, cmp-long and friends — and run them.
 *
 * Milestone 14 found that the fork's decoder read the 23x binop
 * family as a three-code-unit form with the two source registers in
 * separate units. No real DEX uses that form: 23x packs both source
 * registers into ONE code unit (two units total). The hand-built
 * fixtures encoded the same wrong form, so the bug survived until
 * the decoder was audited against the spec; the real apps tested up
 * to milestone 13 only reached binops through lit8//2addr forms.
 *
 * The Java here is shaped so the 23x forms really appear (verified
 * with dexdump — see README.md): every input arrives as a method
 * parameter, so javac cannot constant-fold the arithmetic away, and
 * every intermediate stays live until the result string is composed,
 * so d8 allocates distinct registers instead of collapsing the work
 * into /2addr (in-place) forms.
 */
public class MainActivity extends Activity {

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        TextView view = new TextView(this);
        view.setText(compute(37, 5, 5000000007L, 123456789L,
                1.5f, 2.25f, 1.5, 2.25));
        setContentView(view);
    }

    static String compute(int a, int b, long la, long lb,
                          float fa, float fb, double da, double db) {
        int sum = a + b;          // add-int     -> 42
        int diff = a - b;         // sub-int     -> 32
        int prod = a * b;         // mul-int     -> 185
        int quot = a / b;         // div-int     -> 7
        int rem = a % b;          // rem-int     -> 2
        long lsum = la + lb;      // add-long    -> 5123456796
        long lprod = la * lb;     // mul-long    -> 617283945864197523
        long ldiff = la - lb;     // sub-long    -> 4876543218
        float fsum = fa + fb;     // add-float   -> 3.75
        float fprod = fa * fb;    // mul-float   -> 3.375
        double dsum = da + db;    // add-double  -> 3.75
        double dprod = da * db;   // mul-double  -> 3.375
        double one = 1.0;         // (const-wide/high16 candidate)
        double dscaled = dprod * one; // mul-double -> 3.375
        int cmp = la > lb ? 1 : 0;    // cmp-long    -> 1
        int total = sum + diff + prod + quot + rem; // -> 268
        return "i=" + total
                + " l=" + lsum + "/" + lprod + "/" + ldiff
                + " f=" + fsum + "/" + fprod
                + " d=" + dsum + "/" + dscaled
                + " cmp=" + cmp;
    }
}

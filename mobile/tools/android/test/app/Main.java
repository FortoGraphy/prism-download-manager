package tools.test;

import android.app.Activity;
import android.os.Bundle;
import java.io.File;
import java.util.Map;

/**
 * Runs files/run.sh as a child process of the app; the output goes to files/out.txt. HOME and
 * TMPDIR stay what the system gives an app.
 */
public class Main extends Activity {
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        new Thread(this::run).start();
    }

    private void run() {
        File files = getFilesDir();
        File done = new File(files, "done.txt");
        try {
            ProcessBuilder p = new ProcessBuilder("/system/bin/sh", new File(files, "run.sh").getPath());
            Map<String, String> env = p.environment();
            env.put("LIB", getApplicationInfo().nativeLibraryDir);
            p.directory(files).redirectErrorStream(true).redirectOutput(new File(files, "out.txt"));
            int code = p.start().waitFor();
            write(done, "exit " + code + "\n");
        } catch (Exception e) {
            write(done, e + "\n");
        }
        finish();
    }

    private static void write(File file, String text) {
        try (java.io.FileWriter w = new java.io.FileWriter(file)) {
            w.write(text);
        } catch (java.io.IOException e) {
            android.util.Log.e("tools.test", "no result", e);
        }
    }
}

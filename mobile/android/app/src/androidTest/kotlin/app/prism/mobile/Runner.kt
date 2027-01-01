package app.prism.mobile

import android.app.Application
import android.content.Context
import androidx.test.runner.AndroidJUnitRunner

/** The tests begin at the home screen and not in the first steps, and no tab says what it is for; their own test opens those. */
class Runner : AndroidJUnitRunner() {
    override fun callApplicationOnCreate(app: Application) {
        app.getSharedPreferences("welcome", Context.MODE_PRIVATE).edit().putBoolean("done", true)
            .putBoolean("intro.files", true).putBoolean("intro.browser", true).putBoolean("intro.send", true).commit()
        super.callApplicationOnCreate(app)
    }
}

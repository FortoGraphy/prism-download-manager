package app.prism.mobile.feature.player

import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Intent
import android.util.Log
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.DefaultMediaNotificationProvider
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import app.prism.mobile.R
import app.prism.mobile.i18n.t

/** Keeps the app playing out of sight and shows the notification with the controls. [PrismPlayer] starts and stops it. */
@OptIn(UnstableApi::class)
class PlaybackService : MediaSessionService() {
    override fun onCreate() {
        super.onCreate()
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, t("Player"), NotificationManager.IMPORTANCE_LOW).apply { setShowBadge(false) },
        )
        setMediaNotificationProvider(
            DefaultMediaNotificationProvider.Builder(this).setChannelId(CHANNEL).setNotificationId(NOTIFICATION).build().apply { setSmallIcon(R.drawable.ic_stat_prism) },
        )
        setListener(object : Listener {
            override fun onForegroundServiceStartNotAllowedException() {
                // Playing was started from outside while the app may not run; it goes on as long as the system lets it.
                Log.w("Prism", "the system refused the service of the player")
            }
        })
    }

    override fun onGetSession(info: MediaSession.ControllerInfo): MediaSession? = player.mediaSession()

    /** Swiped away from the recent apps: what plays goes on, what is paused ends. */
    override fun onTaskRemoved(intent: Intent?) {
        if (player.state.value?.running != true) {
            player.stop()
            stopSelf()
        }
    }

    private companion object {
        const val CHANNEL = "player"
        const val NOTIFICATION = 7300
    }
}

package app.prism.mobile.core

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.BatteryManager
import android.os.Build
import android.os.PowerManager
import android.util.Log
import androidx.core.content.ContextCompat
import app.prism.mobile.core.ffi.Connection
import app.prism.mobile.core.ffi.Power
import app.prism.mobile.service.PrismService
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** What the phone is connected through, for the core and for the line under the prism. */
enum class Via { None, Wifi, Mobile, Other }

/** Watches the connection and the battery and tells the core. One for the whole process. */
class Monitors(context: Context, scope: CoroutineScope, core: PrismCore) {
    private val connectivity = context.getSystemService(ConnectivityManager::class.java)
    private val power = context.getSystemService(PowerManager::class.java)

    private val _via = MutableStateFlow(Via.Wifi)
    val via: StateFlow<Via> = _via.asStateFlow()

    private val connection = MutableStateFlow(OFFLINE)

    /** The system keeps the network from Prism, for example a hidden app in its battery saver. */
    private var blocked = false

    /** Without a connection the processor may sleep. When it comes back, the core needs a moment awake to go on. */
    private val awake = power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "Prism:connection").apply { setReferenceCounted(false) }

    /** The mobile data are those of a foreign network. */
    val roams: Boolean get() = connection.value.roaming
    private val battery = MutableStateFlow(readPower(context.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))))

    /** The system's battery saver: no movement on the screen then. */
    val saver: StateFlow<Boolean> get() = _saver
    private val _saver = MutableStateFlow(power.isPowerSaveMode)

    /** The phone is warm: what only pleases the eye stands still. */
    val hot: StateFlow<Boolean> get() = _hot

    /** The screen is lit. */
    val lit: StateFlow<Boolean> get() = _lit
    private val _lit = MutableStateFlow(power.isInteractive)
    private val _hot = MutableStateFlow(false)

    init {
        connectivity.activeNetwork.let { update(it, it?.let(connectivity::getNetworkCapabilities)) }
        try {
            connectivity.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
                private var now: Pair<Network, NetworkCapabilities>? = null

                override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
                    now = network to caps
                    look()
                }

                override fun onBlockedStatusChanged(network: Network, blocked: Boolean) {
                    this@Monitors.blocked = blocked
                    look()
                }

                override fun onLost(network: Network) {
                    now = null
                    look()
                }

                private fun look() = now.let { update(it?.first, it?.second) }
            })
        } catch (e: RuntimeException) {
            // Some Android 11 phones refuse this now and then. Looking is worse than being told,
            // but the app starts and still notices Wi-Fi.
            Log.w("Prism", "the system doesn't tell about the connection", e)
            scope.launch {
                while (true) {
                    delay(LOOK_EVERY)
                    connectivity.activeNetwork.let { update(it, it?.let(connectivity::getNetworkCapabilities)) }
                }
            }
        }
        if (Build.VERSION.SDK_INT >= 29) runCatching {
            power.addThermalStatusListener({ it.run() }) { _hot.value = it >= PowerManager.THERMAL_STATUS_MODERATE }
        }
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                if (i.action == Intent.ACTION_SCREEN_ON || i.action == Intent.ACTION_SCREEN_OFF) {
                    _lit.value = i.action == Intent.ACTION_SCREEN_ON
                    return
                }
                _saver.value = power.isPowerSaveMode
                val sticky = if (i.action == Intent.ACTION_BATTERY_CHANGED) i else c.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
                battery.value = readPower(sticky)
            }
        }
        val filter = IntentFilter(Intent.ACTION_BATTERY_CHANGED).apply { addAction(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED); addAction(Intent.ACTION_SCREEN_ON); addAction(Intent.ACTION_SCREEN_OFF) }
        ContextCompat.registerReceiver(context, receiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
        scope.launch {
            combine(connection, battery, ::Pair).collectLatest { (c, p) ->
                // Going from Wi-Fi to mobile data the phone is offline for a moment.
                if (!c.online) delay(1500)
                core.told {
                    it.setConnection(c)
                    it.setPower(p)
                }
            }
        }
    }

    private fun update(network: Network?, caps: NetworkCapabilities?) {
        val online = network != null && caps != null && !blocked && caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
        if (online && !connection.value.online && PrismService.running) awake.acquire(AWAKE)
        connection.value = if (!online) OFFLINE else Connection(
            online = true,
            metered = !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) &&
                !(android.os.Build.VERSION.SDK_INT >= 30 && caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_TEMPORARILY_NOT_METERED)),
            roaming = !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_ROAMING),
            // Another Wi-Fi has another number, although all the rest is the same: the core then
            // opens its connections anew instead of waiting for the dead ones.
            link = network.networkHandle.toULong(),
        )
        _via.value = when {
            !online -> Via.None
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> Via.Wifi
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> Via.Mobile
            else -> Via.Other
        }
    }

    private fun readPower(i: Intent?): Power {
        val level = i?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
        val scale = i?.getIntExtra(BatteryManager.EXTRA_SCALE, 100) ?: 100
        return Power(
            percent = (if (level < 0 || scale <= 0) 100 else level * 100 / scale).toUInt(),
            charging = (i?.getIntExtra(BatteryManager.EXTRA_PLUGGED, 1) ?: 1) != 0,
            saver = power.isPowerSaveMode,
        )
    }

    private companion object {
        const val LOOK_EVERY = 5000L
        const val AWAKE = 10_000L
        val OFFLINE = Connection(online = false, metered = false, roaming = false)
    }
}

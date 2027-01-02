package sh.zeron.android.ui

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.platform.LocalContext
import sh.zeron.android.core.AppModel

@Composable
fun RequestLocalNetworkOnce(model: AppModel, wanted: Boolean) {
    val context = LocalContext.current
    val request = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) runCatching { model.client.value?.networkPathChanged() }
    }
    LaunchedEffect(wanted) {
        if (wanted && shouldAskForLocalNetwork(context)) {
            prefs(context).edit().putBoolean(ASKED, true).apply()
            request.launch(Manifest.permission.ACCESS_LOCAL_NETWORK)
        }
    }
}

// A relay may itself be on the LAN, even when direct paths are disabled.
// Ask on the first connection attempt. Internet relays can work after a denial.
@Composable
internal fun rememberConnectAction(connect: () -> Unit): () -> Unit {
    val context = LocalContext.current
    val requesting = rememberSaveable { mutableStateOf(false) }
    val request = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        requesting.value = false
        connect()
    }
    return connectClick@{
        if (requesting.value) return@connectClick
        if (shouldAskForLocalNetwork(context)) {
            requesting.value = true
            prefs(context).edit().putBoolean(ASKED, true).apply()
            request.launch(Manifest.permission.ACCESS_LOCAL_NETWORK)
        } else connect()
    }
}

private fun shouldAskForLocalNetwork(context: Context): Boolean =
    localNetworkBlocked(context) && !prefs(context).getBoolean(ASKED, false)

internal fun localNetworkBlocked(context: Context): Boolean =
    Build.VERSION.SDK_INT >= 37 &&
        context.checkSelfPermission(Manifest.permission.ACCESS_LOCAL_NETWORK) != PackageManager.PERMISSION_GRANTED

private fun prefs(context: Context) = context.getSharedPreferences("settings", 0)

private const val ASKED = "localNetworkAsked"

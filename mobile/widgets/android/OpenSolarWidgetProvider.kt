package org.opensolarpi.app.widget

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.widget.RemoteViews
import org.json.JSONObject
import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * OpenSolarPi Android Home-Screen Widget
 * Reads the shared JSON snapshot written by Capacitor Preferences (`group.org.opensolarpi.app`)
 * so users see live Solar W, House Load W, Grid W, and Battery SOC % at a glance.
 */
class OpenSolarWidgetProvider : AppWidgetProvider() {

    override fun onUpdate(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetIds: IntArray
    ) {
        val prefs = context.getSharedPreferences("group.org.opensolarpi.app", Context.MODE_PRIVATE)
        val raw = prefs.getString("opensolar_widget_snapshot", null)

        var siteName = "OpenSolarPi"
        var pvW = 0.0
        var loadW = 0.0
        var soc = 0.0

        if (raw != null) {
            runCatching {
                val obj = JSONObject(raw)
                siteName = obj.optString("siteName", siteName)
                pvW = obj.optDouble("pvPowerW", 0.0)
                loadW = obj.optDouble("loadPowerW", 0.0)
                soc = obj.optDouble("batterySocPct", 0.0)
            }
        }

        val summary = "PV ${fmtWatts(pvW)} · Load ${fmtWatts(loadW)} · SOC ${soc.roundToInt()}%"

        for (appWidgetId in appWidgetIds) {
            val views = RemoteViews(context.packageName, android.R.layout.simple_list_item_2)
            views.setTextViewText(android.R.id.text1, siteName)
            views.setTextViewText(android.R.id.text2, summary)
            appWidgetManager.updateAppWidget(appWidgetId, views)
        }
    }

    private fun fmtWatts(w: Double): String {
        return if (abs(w) >= 1000.0) {
            String.format("%.1f kW", w / 1000.0)
        } else {
            "${w.roundToInt()} W"
        }
    }
}

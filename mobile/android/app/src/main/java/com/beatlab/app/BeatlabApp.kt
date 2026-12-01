package com.beatlab.app

import android.app.Application
import com.beatlab.app.api.Api
import com.beatlab.app.diag.PlaybackLog

class BeatlabApp : Application() {
    override fun onCreate() {
        super.onCreate()
        PlaybackLog.init(this)
        Api.init(this)
    }
}

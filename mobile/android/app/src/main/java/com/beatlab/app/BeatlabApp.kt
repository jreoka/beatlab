package com.beatlab.app

import android.app.Application
import com.beatlab.app.api.Api

class BeatlabApp : Application() {
    override fun onCreate() {
        super.onCreate()
        Api.init(this)
    }
}

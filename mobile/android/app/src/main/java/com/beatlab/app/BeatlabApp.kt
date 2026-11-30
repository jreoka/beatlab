package com.beatlab.app

import android.app.Application
import com.beatlab.app.data.Api

class BeatlabApp : Application() {
    override fun onCreate() {
        super.onCreate()
        Api.init(this)
    }
}

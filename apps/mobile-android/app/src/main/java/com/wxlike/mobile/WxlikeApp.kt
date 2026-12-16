package com.wxlike.mobile

import android.app.Application
import com.wxlike.mobile.di.AppContainer

/** Application：持有全局 [AppContainer]（唯一 WxlikeCore 单核生命周期）。 */
class WxlikeApp : Application() {
    lateinit var container: AppContainer
        private set

    override fun onCreate() {
        super.onCreate()
        container = AppContainer(this)
    }
}

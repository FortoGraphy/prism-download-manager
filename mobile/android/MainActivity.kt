package dev.prism.manager

import android.content.Context
import android.os.Bundle

class MainActivity : TauriActivity() {
  private external fun initTls(context: Context)

  override fun onCreate(savedInstanceState: Bundle?) {
    System.loadLibrary("prism_android_lib")
    initTls(applicationContext)
    super.onCreate(savedInstanceState)
  }
}

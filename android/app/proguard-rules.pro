# Called from Rust by their names.
-keep class ro.heresia.HeresiaActivity { public *; }
# Started by the helper with app_process.
-keep class ro.heresia.Storage { public static void main(java.lang.String[]); }
-keep class dev.xen.ui.XenActivity { *; }
-keep class dev.xen.ui.XenActivity$* { *; }

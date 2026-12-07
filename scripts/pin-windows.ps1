# Lance un exécutable de mesure en priorité haute, épinglé sur des coeurs : sous Windows, sur un
# processeur hybride, le planificateur déplace sinon le banc sur les petits coeurs (temps x5 au
# milieu d'une exécution). Usage : pin-windows.ps1 <exe> <masque d'affinité décimal>
param($exe, $mask)
$p = Start-Process -FilePath $exe -ArgumentList '--bench' -PassThru -NoNewWindow
$p.PriorityClass = 'High'
$p.ProcessorAffinity = [IntPtr][int64]$mask
$p.WaitForExit()
exit $p.ExitCode

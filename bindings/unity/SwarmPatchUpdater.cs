using System;
using System.IO;
using UnityEngine;

/// <summary>
/// The Unity component for SwarmPatch: add it to an object in your first scene and fill in the three
/// fields. Works in Windows, Linux and macOS games (Mono and IL2CPP); does nothing in the editor.
/// </summary>
[AddComponentMenu("SwarmPatch Updater")]
[DefaultExecutionOrder(-32000)]
public class SwarmPatchUpdater : MonoBehaviour
{
    [Serializable]
    public class Status
    {
        /// <summary>off, checking, up_to_date, waiting, downloading, ready or error</summary>
        public string state = "off";
        public string version, new_version, notes, notice, error;
        public bool critical, sharing;
        public long downloaded, total, from_server, from_peers, uploaded;
        public int peers;

        public float Progress => total > 0 ? (float)downloaded / total : 0f;
    }

    [Tooltip("The name that you pass to --app when you publish")]
    public string appName;
    [Tooltip("Your update server, for example https://updates.example.com")]
    public string server;
    [Tooltip("The public key printed by \"swarmpatch-cli keygen\"")]
    public string publicKey;

    /// <summary>Called when the status changes, including download progress.</summary>
    public event Action<Status> StatusChanged;

    /// <summary>
    /// The sharing notice, which you have to show to the player once. If you don't subscribe to this,
    /// nothing is sent over anyone's connection, so all downloads come from your server.
    /// </summary>
    public event Action<string> SharingNotice;

    public Status Current { get; private set; } = new Status();
    public bool UpdateReady => SwarmPatch.Ready;

    string lastJson;
    float nextCheck;

    void Start()
    {
        DontDestroyOnLoad(gameObject);
        if (Application.isEditor) { enabled = false; return; }
        if (!SwarmPatch.Start(appName, server, publicKey, Path.GetDirectoryName(Application.dataPath)))
            Debug.LogWarning("SwarmPatch: updates are off: " + SwarmPatch.StatusJson());
        Application.quitting += SwarmPatch.Stop;
    }

    void Update()
    {
        if (Time.unscaledTime < nextCheck) return;
        nextCheck = Time.unscaledTime + 0.5f;
        if (SharingNotice != null)
        {
            string text = SwarmPatch.Notice();
            if (text != null) SharingNotice(text);
        }
        string json = SwarmPatch.StatusJson();
        if (json == lastJson) return;
        lastJson = json;
        Current = JsonUtility.FromJson<Status>(json);
        StatusChanged?.Invoke(Current);
    }

    /// <summary>The sharing switch in your settings: turning it off stops uploads immediately; updates still arrive.</summary>
    public void SetSharing(bool on) { SwarmPatch.SetSharing(on); }

    /// <summary>"Update now" button: closes the game, installs the update and reopens the game.</summary>
    public void Restart() { if (SwarmPatch.Restart()) Application.Quit(); }
}

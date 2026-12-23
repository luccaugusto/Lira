package dev.lira.downloads

import dev.lira.auth.Account
import java.io.File

/**
 * Where downloaded songs and their cover art are stored: one folder per account under [root].
 * A song's file is named after the song and its quality; while it downloads, it has a `.part` suffix.
 */
class DownloadStorage(private val root: File) {

    fun accountDir(account: Account): File = File(File(root, account.serverId.safe()), account.userId.safe())

    fun coversDir(account: Account): File = File(accountDir(account), COVERS)

    fun songFile(account: Account, trackId: String, quality: DownloadQuality): File =
        File(accountDir(account), "${trackId.safe()}.${quality.fileExtension}")

    fun partFile(song: File): File = File(song.parentFile, song.name + PART)

    fun coverFile(account: Account, itemId: String, tag: String): File = File(coversDir(account), coverName(itemId, tag))

    /** Song files and leftover parts in the account's folder. */
    fun songFiles(account: Account): List<File> = accountDir(account).listFiles()?.filter { it.isFile }.orEmpty()

    fun coverFiles(account: Account): List<File> = coversDir(account).listFiles()?.filter { it.isFile }.orEmpty()

    fun deleteAccount(account: Account) {
        accountDir(account).deleteRecursively()
    }

    /** Deletes the folders of every account not in [keep]. */
    fun deleteAccountsExcept(keep: Set<Account>) {
        root.listFiles()?.forEach { serverDir ->
            serverDir.listFiles()?.forEach { userDir ->
                if (keep.none { it.serverId.safe() == serverDir.name && it.userId.safe() == userDir.name }) userDir.deleteRecursively()
            }
            if (serverDir.listFiles().isNullOrEmpty()) serverDir.delete()
        }
    }

    fun freeBytes(): Long = root.apply { mkdirs() }.usableSpace

    companion object {
        private const val PART = ".part"
        private const val COVERS = "covers"

        /** The song a file in an account's folder belongs to. */
        fun trackIdOf(file: File): String = file.name.substringBefore('.')

        fun coverName(itemId: String, tag: String) = "${itemId.safe()}_${tag.safe()}.jpg"

        /** Ids come from the server, so they must not be able to name another folder. */
        private fun String.safe() = replace(Regex("[^A-Za-z0-9-]"), "_")
    }
}

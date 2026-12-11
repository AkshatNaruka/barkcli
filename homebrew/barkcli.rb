class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.91"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.91/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "fc898452c4cc4746ebe839734e5c5930556ed8da64028a744b51087a0e992355"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.91/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "4bd0c728cb37c0a800019b4033188bdcf5d2fdc952af7f719716edc4bf237cca"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.91/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "0792fee56c01cfe6d8eae44cbebbb865c0f2b83746fe4c79c0a119752d0eec3d"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.91/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "215093982f20abfe6c7433ad9c2c10361138c1bc370f2179e1f7356016c56f78"
    end
  end

  def install
    bin.install "barkcli"
  end

  test do
    system "#{bin}/barkcli", "--version"
  end

  livecheck do
    url :stable
    regex(/^v?(d+(?:.d+)+)$/i)
  end
end

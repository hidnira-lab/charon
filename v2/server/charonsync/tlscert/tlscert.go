// Package tlscert makes and reads the self signed certificate of a charonsync server.
//
// A server that has only an IP address cannot get a certificate that every device trusts,
// so the certificate is made here and its SHA-256 fingerprint travels in the pairing link.
// A device that has the fingerprint accepts that certificate and nothing else. The
// fingerprint is what must never change by accident: a certificate that is made again
// would send every paired device back to pairing.
package tlscert

import (
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/sha256"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/hex"
	"encoding/pem"
	"errors"
	"math/big"
	"net"
	"net/url"
	"os"
	"path/filepath"
	"time"
)

// The names of the files in the data directory.
const (
	CertFile = "tls-cert.pem"
	KeyFile  = "tls-key.pem"
)

const lifetime = 10 * 365 * 24 * time.Hour

// DefaultPort is the port devices use when the operator names the host without one.
const DefaultPort = "8443"

// SplitHost reads what the operator typed for the address of the server: an IP address or
// a name, with an optional port. It returns the host alone (what the certificate is made
// for) and the host with the port (what a device dials).
func SplitHost(typed string) (host, hostPort string) {
	if h, p, err := net.SplitHostPort(typed); err == nil {
		return h, net.JoinHostPort(h, p)
	}
	host = typed
	if len(host) > 1 && host[0] == '[' && host[len(host)-1] == ']' {
		host = host[1 : len(host)-1]
	}
	return host, net.JoinHostPort(host, DefaultPort)
}

// Link is the pairing link a device reads: where the server is, the one time secret or the
// pairing code, and the fingerprint of the certificate to accept.
func Link(hostPort, secretOrCode, fingerprint string) string {
	q := url.Values{"h": {hostPort}, "t": {secretOrCode}, "fp": {fingerprint}}
	return "charon://pair?" + q.Encode()
}

// Ensure makes the certificate and its private key in dir for host (an IP address or a
// name) unless both files are already there. It reports whether it made them. An existing
// pair is never replaced. A lone file is, since a certificate without its key is no use.
func Ensure(dir, host string, now time.Time) (created bool, err error) {
	certPath, keyPath := filepath.Join(dir, CertFile), filepath.Join(dir, KeyFile)
	if exists(certPath) && exists(keyPath) {
		return false, nil
	}
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		return false, err
	}
	serial, err := rand.Int(rand.Reader, new(big.Int).Lsh(big.NewInt(1), 127))
	if err != nil {
		return false, err
	}
	tpl := &x509.Certificate{
		SerialNumber: serial,
		Subject:      pkix.Name{CommonName: "charonsync"},
		// A little before now, so a device whose clock runs behind does not refuse it.
		NotBefore:             now.Add(-time.Hour),
		NotAfter:              now.Add(lifetime),
		KeyUsage:              x509.KeyUsageDigitalSignature,
		ExtKeyUsage:           []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth},
		BasicConstraintsValid: true,
	}
	if ip := net.ParseIP(host); ip != nil {
		tpl.IPAddresses = []net.IP{ip}
	} else {
		tpl.DNSNames = []string{host}
	}
	der, err := x509.CreateCertificate(rand.Reader, tpl, tpl, &key.PublicKey, key)
	if err != nil {
		return false, err
	}
	keyDER, err := x509.MarshalPKCS8PrivateKey(key)
	if err != nil {
		return false, err
	}
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return false, err
	}
	// The key first: a certificate must never be there without it.
	if err := writeAtomic(keyPath, pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: keyDER}), 0o600); err != nil {
		return false, err
	}
	if err := writeAtomic(certPath, pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der}), 0o644); err != nil {
		return false, err
	}
	return true, nil
}

// Fingerprint is the SHA-256 of the DER encoding of the certificate in certFile, as 64
// lowercase hex characters: what a device pins.
func Fingerprint(certFile string) (string, error) {
	raw, err := os.ReadFile(certFile)
	if err != nil {
		return "", err
	}
	block, _ := pem.Decode(raw)
	if block == nil || block.Type != "CERTIFICATE" {
		return "", errors.New("tlscert: " + certFile + " holds no PEM certificate")
	}
	sum := sha256.Sum256(block.Bytes)
	return hex.EncodeToString(sum[:]), nil
}

func exists(path string) bool {
	_, err := os.Stat(path)
	return err == nil
}

// writeAtomic writes to a side file and renames it over path, so a crash leaves the old
// file or none, never half of a new one.
func writeAtomic(path string, data []byte, mode os.FileMode) error {
	tmp := path + ".tmp"
	if err := os.WriteFile(tmp, data, mode); err != nil {
		return err
	}
	if err := os.Rename(tmp, path); err != nil {
		_ = os.Remove(tmp)
		return err
	}
	return nil
}

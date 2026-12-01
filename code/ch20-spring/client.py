# One echo client: connect to 127.0.0.1:PORT, send a line, print the
# answer. Usage: python3 client.py PORT TEXT
import socket, sys
s = socket.create_connection(("127.0.0.1", int(sys.argv[1])), timeout=10)
s.sendall((sys.argv[2] + "\n").encode())
s.shutdown(socket.SHUT_WR)
data = b""
while True:
    b = s.recv(256)
    if not b:
        break
    data += b
print("client got: " + data.decode().strip())
